"use strict";
(function () {
const __factories = new Map();
const __cache = new Map();
const __define = (path, factory) => __factories.set(path, factory);
const __export = (target, name, get) => Object.defineProperty(target, name, { get, enumerable: true, configurable: true });
const __exportAll = (target, source) => { for (const name of Object.keys(source)) if (name !== "default" && !(name in target)) __export(target, name, () => source[name]); };
const __require = (path) => {
  if (__cache.has(path)) return __cache.get(path);
  const exports = {};
  __cache.set(path, exports);
  __factories.get(path)(exports, __require);
  return exports;
};
__define("packages/sync/src/companion/index.ts", function (exports, __require) {
  __exportAll(exports, __require("packages/sync/src/canon.ts"));
  __exportAll(exports, __require("packages/sync/src/hlc.ts"));
  __exportAll(exports, __require("packages/sync/src/order.ts"));
  __exportAll(exports, __require("packages/sync/src/scope.ts"));
  __exportAll(exports, __require("packages/sync/src/scopeState.ts"));
  __exportAll(exports, __require("packages/sync/src/companion/state.ts"));
  __exportAll(exports, __require("packages/sync/src/companion/cycle.ts"));
  __exportAll(exports, __require("packages/sync/src/companion/sendState.ts"));
  __export(exports, "companionSaveLogin", () => __require("packages/sync/src/companion/saves.ts")["companionSaveLogin"]);
  __export(exports, "buildView", () => __require("packages/sync/src/companion/view.ts")["buildView"]);
  __export(exports, "escapedBytes", () => __require("packages/sync/src/companion/logins.ts")["escapedBytes"]);
  __export(exports, "fillableOrigin", () => __require("packages/sync/src/companion/logins.ts")["fillableOrigin"]);
  __export(exports, "INDEX_HEADER_BYTES", () => __require("packages/sync/src/companion/logins.ts")["INDEX_HEADER_BYTES"]);
  __export(exports, "LONGEST_OWNER_ESCAPED_BYTES", () => __require("packages/sync/src/companion/logins.ts")["LONGEST_OWNER_ESCAPED_BYTES"]);
  __export(exports, "LONGEST_PROFILE_ESCAPED_BYTES", () => __require("packages/sync/src/companion/logins.ts")["LONGEST_PROFILE_ESCAPED_BYTES"]);
  __export(exports, "LONGEST_SEALED", () => __require("packages/sync/src/companion/logins.ts")["LONGEST_SEALED"]);
  __export(exports, "LONGEST_USERNAME", () => __require("packages/sync/src/companion/logins.ts")["LONGEST_USERNAME"]);
  __export(exports, "MOST_INDEX_BYTES", () => __require("packages/sync/src/companion/logins.ts")["MOST_INDEX_BYTES"]);
  __export(exports, "MOST_LOGIN_BYTES", () => __require("packages/sync/src/companion/logins.ts")["MOST_LOGIN_BYTES"]);
  __export(exports, "MOST_LOGINS", () => __require("packages/sync/src/companion/logins.ts")["MOST_LOGINS"]);
  __export(exports, "ROW_OVERHEAD", () => __require("packages/sync/src/companion/logins.ts")["ROW_OVERHEAD"]);












});
__define("packages/sync/src/canon.ts", function (exports, __require) {
  __export(exports, "canonical", () => canonical);
function canonical(value         )         {
  return write(value)          ;
}

function write(value         )                     {
  if (Array.isArray(value)) return `[${Array.from(value, (item) => write(item) ?? "null").join(",")}]`;
  if (value && typeof value === "object") {
    const members           = [];
    for (const key of Object.keys(value).sort()) {
      const member = write((value                           )[key]);
      if (member !== undefined) members.push(`${JSON.stringify(key)}:${member}`);
    }
    return `{${members.join(",")}}`;
  }
  return JSON.stringify(value);
}

});
__define("packages/sync/src/hlc.ts", function (exports, __require) {
  __export(exports, "MOST_CLOCK_LEAD", () => MOST_CLOCK_LEAD);
  __export(exports, "hlcWall", () => hlcWall);
  __export(exports, "Clock", () => Clock);
                         

const MOST_CLOCK_LEAD = 30 * 86_400_000;
const WALL_DIGITS = 9;
const WALL_MAX = 36 ** WALL_DIGITS - 1;
const COUNTER_DIGITS = 4;
const COUNTER_MAX = 36 ** COUNTER_DIGITS - 1;
const OLDEST_COUNTER_DIGITS = 12;

const clamp = (n        , max        ) => Math.min(Math.max(0, Math.floor(n)), max);

const formatHLC = (wall        , counter        , device        )      =>
  `${clamp(wall, WALL_MAX).toString(36).padStart(WALL_DIGITS, "0")}.${clamp(counter, COUNTER_MAX).toString(36).padStart(COUNTER_DIGITS, "0")}.${device}`;

const WALL_SHAPE = new RegExp(`^[0-9a-z]{${WALL_DIGITS}}$`);
const COUNTER_SHAPE = new RegExp(`^[0-9a-z]{${COUNTER_DIGITS},${OLDEST_COUNTER_DIGITS}}$`);

function parseHLC(h     )                                           {
  const [wall = "", counter = "", ...device] = h.split(".");
  if (!device.length || !WALL_SHAPE.test(wall) || !COUNTER_SHAPE.test(counter)) return null;
  return { wall: parseInt(wall, 36), counter: parseInt(counter, 36) };
}

const hlcWall = (h     ) => parseInt(h.slice(0, WALL_DIGITS), 36);

class Clock {
          wall = 0;
          counter = 0;
           device        ;
                   now              ;

  constructor(device        , last             , now               = Date.now) {
    this.device = device;
    this.now = now;
    if (last) this.observe(last);
  }

  tick()      {
    const t = clamp(this.now(), WALL_MAX);
    if (t > this.wall) {
      this.wall = t;
      this.counter = 0;
    } else if (this.counter >= COUNTER_MAX) {
      if (this.wall < WALL_MAX) {
        this.wall++;
        this.counter = 0;
      }
    } else {
      this.counter++;
    }
    return formatHLC(this.wall, this.counter, this.device);
  }

  at(time        )      {
    const now = this.now();
    return formatHLC(Number.isNaN(time) ? now : Math.min(time, now), 0, this.device);
  }

  retryAt(h     ) {
    const parsed = parseHLC(h);
    if (!parsed) return Infinity;
    const at = parsed.wall - MOST_CLOCK_LEAD;
    return at > Math.max(0, this.now()) ? at : undefined;
  }

  observe(h     ) {
    const parsed = parseHLC(h);
    if (!parsed || parsed.wall > Math.max(0, this.now()) + MOST_CLOCK_LEAD) return;
    let { wall, counter } = parsed;
    if (counter > COUNTER_MAX) [wall, counter] = wall >= WALL_MAX ? [WALL_MAX, COUNTER_MAX] : [wall + 1, 0];
    if (wall > this.wall || (wall === this.wall && counter > this.counter)) {
      this.wall = wall;
      this.counter = counter;
    }
  }

  get last()      {
    return formatHLC(this.wall, this.counter, this.device);
  }
}

});
__define("packages/sync/src/order.ts", function (exports, __require) {
  __export(exports, "assignPositions", () => assignPositions);
const DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE = DIGITS.length;
const BASE62 = /^[0-9A-Za-z]+$/;
const digit = (c                    ) => (c === undefined ? 0 : DIGITS.indexOf(c));

function positionBetween(a        , b               )         {
  let head = "";
  for (;;) {
    if (b !== null && a >= b) throw new Error(`positionBetween: ${a} >= ${b}`);
    if (b !== null) {
      let n = 0;
      while ((a[n] ?? "0") === b[n]) n++;
      if (n > 0) {
        head += b.slice(0, n);
        a = a.slice(n);
        b = b.slice(n);
        continue;
      }
    }
    const da = digit(a[0]);
    const db = b !== null ? digit(b[0]) : BASE;
    if (db - da > 1) return head + DIGITS[Math.round((da + db) / 2)] ;
    if (b !== null && b.length > 1) return head + b.slice(0, 1);
    head += DIGITS[da] ;
    a = a.slice(1);
    b = null;
  }
}

function assignPositions(existing                        )           {
  const tails           = [];
  const previous = new Array        (existing.length).fill(-1);
  existing.forEach((p, i) => {
    if (typeof p !== "string" || !BASE62.test(p) || p.endsWith("0")) return;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (existing[tails[mid] ]  < p) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) previous[i] = tails[lo - 1] ;
    tails[lo] = i;
  });
  const keep = new Set        ();
  for (let i = tails.length ? tails[tails.length - 1]  : -1; i >= 0; i = previous[i] ) keep.add(i);

  const out = new Array        (existing.length);
  for (const i of keep) out[i] = existing[i] ;
  const nextKept = new Array               (existing.length);
  let next                = null;
  for (let i = existing.length - 1; i >= 0; i--) {
    nextKept[i] = next;
    if (keep.has(i)) next = out[i] ;
  }
  let before = "";
  for (let i = 0; i < existing.length; i++) {
    if (keep.has(i)) {
      before = out[i] ;
      continue;
    }
    out[i] = positionBetween(before, nextKept[i] ?? null);
    before = out[i] ;
  }
  return out;
}

});
__define("packages/sync/src/scope.ts", function (exports, __require) {
  __export(exports, "ingestSnapshot", () => ingestSnapshot);
  __export(exports, "startRebase", () => startRebase);
  __export(exports, "rebasing", () => rebasing);
  __export(exports, "takeSessionBaseWrites", () => takeSessionBaseWrites);
  __export(exports, "restoreJournal", () => restoreJournal);
  __export(exports, "writtenSeq", () => writtenSeq);
  __export(exports, "pull", () => pull);
  __export(exports, "compact", () => compact);
  __export(exports, "syncScope", () => syncScope);
  __exportAll(exports, __require("packages/sync/src/scopeKeys.ts"));
  __export(exports, "compactionDue", () => __require("packages/sync/src/compaction.ts")["compactionDue"]);
  __export(exports, "flush", () => __require("packages/sync/src/outgoing.ts")["flush"]);
  __export(exports, "parseSyncFile", () => __require("packages/sync/src/syncFile.ts")["parseSyncFile"]);
const { canonical } = __require("packages/sync/src/canon.ts");
const { hlcWall, MOST_CLOCK_LEAD } = __require("packages/sync/src/hlc.ts");
const { deferredFiles, holdsBack, noteFileHealth } = __require("packages/sync/src/fileHealth.ts");
const { baseKeysWith, baseWritesUnder, dropBase, dropRecord, putBase, putRecord, visible } = __require("packages/sync/src/scopeKeys.ts");

const { covered, isApplied, markApplied, raiseApplied } = __require("packages/sync/src/applied.ts");
const { awaitsRecovery, cancelIfRaced, countReapplied, failedTargets, finishWriteAhead, settleOwedRetirements, startApplying, takeReapplied, writeAhead } = __require("packages/sync/src/applyBatches.ts");
const { recoverBatches } = __require("packages/sync/src/applyRecovery.ts");
const { ingestOrder, parseSyncFile } = __require("packages/sync/src/syncFile.ts");
const { discardUnsent, flush, settleWhenDurable, utf8Size } = __require("packages/sync/src/outgoing.ts");
const { DEFAULTS, newestSnapshot, prune, retiredBy, compactionDue } = __require("packages/sync/src/compaction.ts");



const { has, own, putOwn, recordOrder, see } = __require("packages/sync/src/scopeState.ts");


function mergeRecord(state            , key        , record            , clock       )          {
  clock.observe(record.h);
  const current = own(state.records, key);
  if (current && recordOrder(current, record) >= 0) return false;
  putRecord(state, key, record);
  return true;
}

function ingestLog(state            , file         , clock       , changed             ) {
  see(state, file.device, file.at);
  if (isApplied(state, [file.device, file.seq])) return undefined;
  let retry                    ;
  for (const op of file.ops) {
    const at = clock.retryAt(op.h);
    if (at !== undefined) retry = Math.min(retry ?? Infinity, at);
    else if (mergeRecord(state, op.k, { h: op.h, v: op.v, o: [file.device, file.seq] }, clock)) changed.add(op.k);
  }
  if (retry === undefined) markApplied(state, file.device, file.seq);
  return retry;
}

function ingestSnapshot(state            , file              , clock       , changed             ) {
  for (const [device, at] of Object.entries(file.seen)) see(state, device, at);
  see(state, file.device, file.at);
  const caps = new Map                ();
  let retry                    ;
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
    const record = state.records[key] ;
    if (unsent.get(key) !== record.h && own(state.skippedOversized, key) !== record.h && !has(file.records, key) && covered(file.vv, record.o)) {
      dropRecord(state, key);
      changed.add(key);
    }
  }
  for (const [device, seq] of Object.entries(file.vv)) raiseApplied(state, device, Math.min(seq, caps.get(device) ?? Infinity));
  return retry;
}

const parseBase = (json                    ) => (json === undefined ? undefined : (JSON.parse(json)           ));

                                                            
                                                    

                                                                         
const extractedFrom = new WeakMap                                    ();

function unchangedSinceExtracted(state            , adapter         , source                    ) {
  const last = source && extractedFrom.get(state)?.get(adapter.prefix);
  return !!last && last.source === source && last.joined === state.joined && last.baseWrites === baseWritesUnder(state, adapter.prefix);
}

function noteExtracted(state            , adapter         , source                    ) {
  if (!source) return;
  let byPrefix = extractedFrom.get(state);
  if (!byPrefix) extractedFrom.set(state, (byPrefix = new Map()));
  byPrefix.set(adapter.prefix, { source, baseWrites: baseWritesUnder(state, adapter.prefix), joined: state.joined });
}

function startRebase(state            , id         ) {
  state.rebase = [];
  if (id === undefined) delete state.rebaseId;
  else state.rebaseId = id;
}

const rebasing = (state            , adapter         ) => !!state.rebase && !!adapter.sessionBacked && !state.rebase.includes(adapter.prefix);

const sessionWritesAtStart = new WeakMap                                                      ();

function sessionBaseWritesSinceStart(state            )         {
  const start = sessionWritesAtStart.get(state);
  return start ? start.prefixes.reduce((n, prefix, i) => n + baseWritesUnder(state, prefix) - start.before[i] , 0) : 0;
}

const rebasesFinished = new WeakMap                    ();

function takeSessionBaseWrites(state            )         {
  const writes = sessionBaseWritesSinceStart(state) + (rebasesFinished.get(state) ?? 0);
  const start = sessionWritesAtStart.get(state);
  if (start) start.before = start.prefixes.map((prefix) => baseWritesUnder(state, prefix));
  rebasesFinished.delete(state);
  return writes;
}

const publishesLate = (state            , adapter         ) => !!adapter.publishAfterPull || rebasing(state, adapter);

function noteRebased(state            , adapter         ) {
  if (!rebasing(state, adapter)) return;
  for (const key of baseKeysWith(state, adapter.prefix)) if (!has(state.records, key)) dropBase(state, key);
  state.rebase .push(adapter.prefix);
  rebasesFinished.set(state, (rebasesFinished.get(state) ?? 0) + 1);
}

async function changesOf(state            , adapter         , now        , options               = {}) {
  if (adapter.adoptRemoteOnJoin && !state.joined) return null;
  const adopting = rebasing(state, adapter);
  if (adopting && holdsBack(state, now, options.damagedGiveUp ?? DEFAULTS.damagedGiveUp)) return { changes: [], settle: undefined, source: undefined };
  const source = adapter.extractsOnlyFrom?.();
  if (unchangedSinceExtracted(state, adapter, source)) return { changes: [], settle: undefined, source: undefined };
  let pending                     = null;
  const queued = (key        ) => (pending ??= new Set([...state.outbox, ...(state.journal ?? []).flatMap((f) => f.ops)].map((op) => op.k))).has(key);
  const extractWith = (baseJson                                     ) =>
    Promise.resolve(adapter.extract((key) => parseBase(baseJson(key)), queued, now, (key) => has(state.records, key), (key) => own(state.records, key)?.v, (key) => own(state.records, key)?.h, baseJson));
  const first = await extractWith((key) => own(state.base, key));
  const extraction = first && state.applying ? await recoverBatches(state, adapter.prefix, first, adapter.extractUsesBase ? extractWith : null, !!adapter.savesWhole, options) : first;
  if (!extraction) return null;
  const changes           = [];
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
    const key = keys[i] ;
    if (!has(state.base, key) || values.has(key) || ignore?.(key) || unsettled?.get(key)?.has("null")) continue;
    changes.push({ key, value: null, json: "null" });
  }
  return { changes, settle: extraction.published, source };
}

function stampOf(state            , adapter         , clock       , { key, value }        )      {
  const editedAt = !own(state.records, key) && value !== null ? adapter.editedAt?.(value) : undefined;
  return editedAt !== undefined ? clock.at(editedAt) : clock.tick();
}

async function candidateStamps(state            , adapter         , clock       , now        , options               )                  {
  const found = await changesOf(state, adapter, now, options);
  return new Map((found?.changes ?? []).map((change) => [change.key, { json: change.json, h: stampOf(state, adapter, clock, change) }]));
}

async function publishAdapter(state            , adapter         , clock       , device        , now        , options                          , stamps         )                       {
  const published = new Set        ();
  const found = await changesOf(state, adapter, now, options);
  if (!found) return published;
  for (const change of found.changes) {
    const { key, value, json } = change;
    if (value === null) dropBase(state, key);
    else putBase(state, key, json);
    const candidate = stamps?.get(key);
    const h = candidate?.json === json ? candidate.h : stampOf(state, adapter, clock, change);
    const known = own(state.records, key);
    const record             = { h, v: value, o: [device, state.seq + 1] };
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

function restoreJournal(state            , batches           , clock       , written = 0) {
  for (const file of [...batches].sort((a, b) => a.seq - b.seq)) {
    const pending = state.journal?.findIndex((batch) => batch.device === file.device && batch.seq === file.seq) ?? -1;
    if (pending >= 0) {
      const previous = state.journal [pending] ;
      const pairs = new Set(file.ops.map((op) => JSON.stringify([op.k, op.h])));
      const ops = previous.ops.filter((op) => pairs.has(JSON.stringify([op.k, op.h])));
      if (ops.length !== previous.ops.length) {
        const kept = new Set(ops);
        discardUnsent(state, previous.ops.filter((op) => !kept.has(op)));
        state.journal [pending] = { ...previous, ops };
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
      const restored             = { h: op.h, v: op.v, o: [file.device, file.seq] };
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

const writtenSeq = (state            ) => state.seq - (state.journal?.length ?? 0);

async function pull(state            , transport           , scope        , clock       , now        , options               = {}) {
  const { damagedGiveUp } = { ...DEFAULTS, ...options };
  const bounded = options.maxPayloadBytes !== undefined;
  const known = Object.entries(state.files).filter(([, file]) => file.k !== "bad" || bounded && now >= file.at && now - file.at < 300_000);
  const deferred = deferredFiles(state, now);
  const listing = await transport.read(scope, [...known.map(([id]) => id), ...deferred.keys()]);
  const changed = new Set        ();
  const parsed                                              = [];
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

async function applyAdapter(state            , adapter         , keys             , now        , horizon        , held               , deferred             )                   {
  const mine = new Set([...keys].filter((k) => k.startsWith(adapter.prefix)));
  if (!mine.size) return true;
  const view = visible(state, adapter.prefix);
  const applyAs = (state.applyAs ??= {});
  applyAs[adapter.prefix] ??= state.joined ? "joined" : "joining";
  const settle = (key        ) => {
    if (view.has(key)) putBase(state, key, canonical(view.get(key)));
    else dropBase(state, key);
  };
  const landed = new Set        ();
  const changing = new Set([...mine].filter((key) => (own(state.base, key) ?? "null") !== (view.has(key) ? canonical(view.get(key)) : "null")));
  let ok                 = false;
  try {
    const records = {
      known: (key        ) => has(state.records, key),
      now,
      horizon,
      joined: applyAs[adapter.prefix] === "joined",
      held,
      rebasing: rebasing(state, adapter),
      landed: (key        ) => void landed.add(key),
      defer: (key        ) => void (mine.has(key) && deferred.add(key)),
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

async function compact(state            , transport           , scope        , device        , now        , options               = {}, force = false) {
  const o = { ...DEFAULTS, ...options };
  if (!force && !compactionDue(state, now, o)) {
    const own = newestSnapshot(Object.entries(state.files), device);
    if (own) await prune(state, transport, scope, retiredBy(Object.entries(state.files), own[0], own[1].vv ?? {}, now, o.pruneGrace, "logs")).catch((error) => console.warn("[sync] removing covered files failed", error));
    return false;
  }
  await flush(state, transport, scope, device, now, options);
  const records                             = {};
  const dropped                          = [];
  const tombstoneTTL = Object.keys(state.extra).length ? 2 * o.tombstoneTTL : o.tombstoneTTL;
  for (const [key, record] of Object.entries(state.records)) {
    const drop = record.v === null ? now - hlcWall(record.h) > tombstoneTTL || hlcWall(record.h) - now > MOST_CLOCK_LEAD : o.expired(key, record.v, now) || (o.writeDeadline?.(key, record.v) ?? Infinity) <= now;
    if (drop) dropped.push([key, record.h]);
    else putOwn(records, key, record);
  }
  const vv = { ...state.vv };
  const file               = { v: 1, kind: "snapshot", device, at: now, vv, seen: { ...state.seen }, records };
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

                                                                                                                                                                    

async function syncScope(args   
                
                    
                       
                      
               
                 
                     
                         
 )                       {
  const { scope, state, transport, adapters, clock, device, options } = args;
  const now = args.now ?? Date.now;
  startApplying(state, now(), options);
  await settleOwedRetirements(state, options);
  const sessionPrefixes = adapters.filter((a) => a.sessionBacked).map((a) => a.prefix);
  sessionWritesAtStart.set(state, { prefixes: sessionPrefixes, before: sessionPrefixes.map((prefix) => baseWritesUnder(state, prefix)) });
  let published = 0;
  const stamps = new Map                 ();
  for (const adapter of adapters) {
    if (publishesLate(state, adapter)) stamps.set(adapter, await candidateStamps(state, adapter, clock, now(), options));
    else published += (await publishAdapter(state, adapter, clock, device, now(), options)).size;
  }
  await flush(state, transport, scope, device, now, options);
  const changed = await pull(state, transport, scope, clock, now(), options);
  const held = holdsBack(state, now(), options?.damagedGiveUp ?? DEFAULTS.damagedGiveUp);
  const keys = new Set([...state.unapplied, ...changed]);
  if (!held) for (const adapter of adapters) if (rebasing(state, adapter)) for (const key of Object.keys(state.records)) if (key.startsWith(adapter.prefix)) keys.add(key);
  const unapplied           = [];
  let heldApply = false;
  let journalFailed = false;
  const applyHeld = () => !!options?.holdApply?.();
  for (const adapter of adapters) {
    const publishLate = async () => {
      const late = publishesLate(state, adapter) && held ? new Set        () : await publishAdapter(state, adapter, clock, device, now(), options, stamps.get(adapter));
      published += late.size;
      for (const key of late) keys.delete(key);
      return late;
    };
    const late = await publishLate();
    for (const key of state.unapplied) if (key.startsWith(adapter.prefix) && !late.has(key)) keys.add(key);
    heldApply ||= applyHeld();
    const rebaseWaits = held && rebasing(state, adapter);
    const deferred = new Set        ();
    const ahead                    = heldApply || rebaseWaits ? null : await writeAhead(state, adapter.prefix, keys, now(), options);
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
  const waitedOut = !!state.awaitRemote && now() - state.awaitSince  > (options?.damagedGiveUp ?? DEFAULTS.damagedGiveUp);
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

});
__define("packages/sync/src/scopeKeys.ts", function (exports, __require) {
  __export(exports, "visible", () => visible);
  __export(exports, "recordsWith", () => recordsWith);
  __export(exports, "trackTouchedKeys", () => trackTouchedKeys);
  __export(exports, "baseWritesUnder", () => baseWritesUnder);
  __export(exports, "putRecord", () => putRecord);
  __export(exports, "dropRecord", () => dropRecord);
  __export(exports, "baseKeysWith", () => baseKeysWith);
  __export(exports, "putBase", () => putBase);
  __export(exports, "dropBase", () => dropBase);
const { has, own, putOwn } = __require("packages/sync/src/scopeState.ts");

function visible(state            , prefix        )                       {
  const out = new Map                 ();
  const { records } = state;
  for (const key in records) {
    if (!key.startsWith(prefix)) continue;
    const value = records[key] .v;
    if (value !== null) out.set(key, value);
  }
  return out;
}

function recordsWith(state            , prefix        )                         {
  const out                         = [];
  const { records } = state;
  for (const key in records) if (key.startsWith(prefix)) out.push([key, records[key] ]);
  return out;
}

                                                               
const touching = new WeakMap                              ();

function trackTouchedKeys(state            )                                             {
  const touched              = { records: new Set(), base: new Set() };
  let all = touching.get(state);
  if (!all) touching.set(state, (all = new Set()));
  all.add(touched);
  return {
    touched,
    stop: () => {
      all.delete(touched);
      if (!all.size && touching.get(state) === all) touching.delete(state);
    },
  };
}

function touch(state            , kind                   , key        ) {
  const all = touching.get(state);
  if (all) for (const touched of all) touched[kind].add(key);
}

const baseWrites = new WeakMap                                 ();

function baseWritesUnder(state            , prefix        )         {
  let counts = baseWrites.get(state);
  if (!counts) baseWrites.set(state, (counts = new Map()));
  const count = counts.get(prefix);
  if (count !== undefined) return count;
  counts.set(prefix, 0);
  return 0;
}

function countBaseWrite(state            , key        ) {
  baseWrites.get(state)?.forEach((count, prefix, counts) => {
    if (key.startsWith(prefix)) counts.set(prefix, count + 1);
  });
}

function putRecord(state            , key        , record            ) {
  if (own(state.skippedOversized, key) !== record.h) delete state.skippedOversized?.[key];
  putOwn(state.records, key, record);
  touch(state, "records", key);
}

function dropRecord(state            , key        ) {
  if (!has(state.records, key)) return;
  delete state.skippedOversized?.[key];
  delete state.records[key];
  touch(state, "records", key);
}

                                                                 
const baseIndexes = new WeakMap                                     ();

function baseKeysWith(state            , prefix        )                    {
  let byPrefix = baseIndexes.get(state);
  if (!byPrefix) baseIndexes.set(state, (byPrefix = new Map()));
  let keys = byPrefix.get(prefix);
  if (!keys) {
    const live = new Set        ();
    for (const key in state.base) if (key.startsWith(prefix)) live.add(key);
    byPrefix.set(prefix, (keys = { live, listed: null }));
  }
  return (keys.listed ??= [...keys.live]);
}

function putBase(state            , key        , json        ) {
  const known = own(state.base, key);
  if (known === json) return;
  putOwn(state.base, key, json);
  touch(state, "base", key);
  countBaseWrite(state, key);
  if (known !== undefined) return;
  baseIndexes.get(state)?.forEach((keys, prefix) => {
    if (!key.startsWith(prefix)) return;
    keys.live.add(key);
    keys.listed = null;
  });
}

function dropBase(state            , key        ) {
  if (!has(state.base, key)) return;
  delete state.base[key];
  touch(state, "base", key);
  countBaseWrite(state, key);
  baseIndexes.get(state)?.forEach((keys) => {
    if (keys.live.delete(key)) keys.listed = null;
  });
}

});
__define("packages/sync/src/scopeState.ts", function (exports, __require) {
  __export(exports, "recordOrder", () => recordOrder);
function recordOrder(a            , b            ) {
  if (a.h !== b.h) return a.h < b.h ? -1 : 1;
  if ((a.v === null) !== (b.v === null)) return a.v === null ? 1 : -1;
  if (a.o[0] !== b.o[0]) return a.o[0] < b.o[0] ? -1 : 1;
  return a.o[1] - b.o[1];
}
  __export(exports, "own", () => own);
  __export(exports, "has", () => has);
  __export(exports, "putOwn", () => putOwn);
  __export(exports, "emptyScope", () => emptyScope);
  __export(exports, "see", () => see);
                                    

                                                   
                                                           
                                            

                                                                                                
                            
       
                   
                 
             
                             
                               
                                      
  
                                              

                                                                                                                                                                                            

                                                                                                                              

                          
                                      
                               
                      
                             
                                  
                                  
                                  
                                        
              
               
                                         
                      
                               
                                      
                               
                  
                        
                      
                    
                    
                                                 
                          
                     
                  
  

const own =    (map                                         , key        )                => (map !== undefined && Object.hasOwn(map, key) ? map[key] : undefined);

const has = (map                    , key        ) => map !== undefined && Object.hasOwn(map, key);

function putOwn   (map                   , key        , value   ) {
  if (key === "__proto__" && !Object.hasOwn(map, key)) Object.defineProperty(map, key, { value, writable: true, enumerable: true, configurable: true });
  else map[key] = value;
}

const emptyScope = ()             => ({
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

                            
                                                                                     
                                                                            
                                                      
 

                       
                                           
                    
                                         
                    
  

                          
                               
                                    
                                       
                                       
                                          
                                                             
  

                            
                              
              
                  
                  
                  
                     
                            
                           
  

                          
                 
          
                                   
                                     
                
                                    
                                     
                                            
                                                  
                                                    
                                                                                                                                                              
                                                
                                          
                              
                          
                             
                            
                       
 

                            
                           
                                  
                                               
                                           
                                                                      
                                                                  
                        
                             
                            
                           
                           
                      
                         
                                                  
                            
                                                         
                  
                        
                           
  

function see(state            , device        , at        ) {
  const known = own(state.seen, device);
  if (known === undefined || at > known) putOwn(state.seen, device, at);
}

});
__define("packages/sync/src/compaction.ts", function (exports, __require) {
  __export(exports, "DEFAULTS", () => DEFAULTS);
  __export(exports, "newestSnapshot", () => newestSnapshot);
  __export(exports, "retiredBy", () => retiredBy);
  __export(exports, "prune", () => prune);
  __export(exports, "compactionDue", () => compactionDue);
const { covered } = __require("packages/sync/src/applied.ts");
const { own } = __require("packages/sync/src/scopeState.ts");

const DEFAULTS                                                                                                                                                                                                                             = {
  expired: () => false,
  tombstoneTTL: 45 * 86_400_000,
  compactAfterFiles: 40,
  compactAfterLogs: 400,
  compactLogShare: 0.25,
  compactInterval: 10 * 60_000,
  pruneGrace: 60 * 60_000,
  damagedGiveUp: 86_400_000,
};

                                                       

const dominates = (vv                        , other                        ) => Object.entries(other).every(([d, s]) => (own(vv, d) ?? 0) >= s);

function newestSnapshot(entries             , device         ) {
  let newest                       ;
  for (const entry of entries) if (entry[1].k === "snapshot" && (!device || entry[1].d === device) && (!newest || entry[1].at > newest[1].at)) newest = entry;
  return newest;
}

function retiredBy(entries             , snapshotId        , vv                        , now        , pruneGrace        , kinds                             ) {
  return entries
    .filter(([fileId, f]) => {
      if (fileId === snapshotId || now - f.at < pruneGrace) return false;
      if (f.k === "log") return covered(vv, [f.d, f.s ?? Infinity]);
      if (f.k === "snapshot") return kinds === "logsAndSnapshots" && dominates(vv, f.vv ?? {});
      return false;
    })
    .map(([fileId]) => fileId);
}

async function prune(state            , transport           , scope        , ids          ) {
  if (!ids.length) return;
  await transport.remove(scope, ids);
  for (const fileId of ids) delete state.files[fileId];
}

function compactionDue(state            , now        , options               = {}) {
  const o = { ...DEFAULTS, ...options };
  const entries = Object.entries(state.files);
  const latest = newestSnapshot(entries);
  if (now - Math.max(state.snapshotAt, latest?.[1].at ?? 0) < o.compactInterval) return false;
  const base = latest?.[1].vv ?? {};
  let logs = 0;
  let logBytes = 0;
  for (const [, f] of entries) {
    if (f.k !== "log" || covered(base, [f.d, f.s ?? Infinity]) || !covered(state.vv, [f.d, f.s ?? Infinity])) continue;
    logs++;
    logBytes += f.b ?? 0;
  }
  if (logs <= o.compactAfterFiles) return false;
  return logs >= o.compactAfterLogs || logBytes >= o.compactLogShare * (latest?.[1].b ?? 0);
}


});
__define("packages/sync/src/applied.ts", function (exports, __require) {
  __export(exports, "covered", () => covered);
  __export(exports, "markApplied", () => markApplied);
  __export(exports, "isApplied", () => isApplied);
  __export(exports, "raiseApplied", () => raiseApplied);
const { own, putOwn } = __require("packages/sync/src/scopeState.ts");

const covered = (vv                        , [device, seq]        ) => (own(vv, device) ?? 0) >= seq;

function sortedIndex(list          , seq        ) {
  let lo = 0;
  let hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid]  < seq) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

function markApplied(state            , device        , seq        ) {
  if (covered(state.vv, [device, seq])) return;
  const extra = own(state.extra, device) ?? [];
  const at = sortedIndex(extra, seq);
  if (extra[at] !== seq) extra.splice(at, 0, seq);
  let top = own(state.vv, device) ?? 0;
  let taken = 0;
  while (extra[taken] === top + 1) top = extra[taken++] ;
  putOwn(state.vv, device, top);
  const left = taken ? extra.slice(taken) : extra;
  if (left.length) putOwn(state.extra, device, left);
  else delete state.extra[device];
}

const isApplied = (state            , [device, seq]        ) => {
  if (covered(state.vv, [device, seq])) return true;
  const extra = own(state.extra, device);
  return !!extra && extra[sortedIndex(extra, seq)] === seq;
};

function raiseApplied(state            , device        , seq        ) {
  if (seq <= (own(state.vv, device) ?? 0)) return;
  putOwn(state.vv, device, seq);
  const extra = (own(state.extra, device) ?? []).filter((s) => s > seq);
  let taken = 0;
  for (let top = seq; extra[taken] === top + 1; top++) putOwn(state.vv, device, extra[taken++] );
  const left = extra.slice(taken);
  if (left.length) putOwn(state.extra, device, left);
  else delete state.extra[device];
}

});
__define("packages/sync/src/outgoing.ts", function (exports, __require) {
  __export(exports, "settleWhenDurable", () => settleWhenDurable);
  __export(exports, "settleDurable", () => settleDurable);
  __export(exports, "utf8Size", () => utf8Size);
  __export(exports, "discardUnsent", () => discardUnsent);
  __export(exports, "recoverRemovedOutgoing", () => recoverRemovedOutgoing);
  __export(exports, "flush", () => flush);
const { dropBase, dropRecord, putRecord } = __require("packages/sync/src/scopeKeys.ts");
const { markApplied } = __require("packages/sync/src/applied.ts");
const { own, putOwn, see } = __require("packages/sync/src/scopeState.ts");
const { parseSyncFile } = __require("packages/sync/src/syncFile.ts");

const settling = new WeakMap                            ();

function settleWhenDurable(state            , settle            ) {
  const queue = settling.get(state);
  if (queue) queue.push(settle);
  else settling.set(state, [settle]);
}

function settleDurable(state            ) {
  const queue = settling.get(state);
  if (!queue) return;
  settling.delete(state);
  for (const settle of queue) settle();
}

function appendOutgoing(state            , device        , now        , ops                , updateOrigins         ) {
  const seq = ++state.seq;
  if (updateOrigins) {
    for (const op of ops) {
      const record = own(state.records, op.k);
      if (record?.h === op.h) putRecord(state, op.k, { ...record, o: [device, seq] });
    }
  }
  (state.journal ??= []).push({ v: 1, kind: "log", device, seq, at: now, ops });
}

function utf8Size(text        )         {
  if (!/[^\x00-\x7f]/.test(text)) return text.length;
  let bytes = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ;
    if (code <= 0x7f) bytes += 1;
    else if (code <= 0x7ff) bytes += 2;
    else bytes += char.length === 2 ? 4 : 3;
  }
  return bytes;
}

function discardUnsent(state            , ops                ) {
  for (const op of ops) {
    if (own(state.records, op.k)?.h !== op.h) continue;
    dropRecord(state, op.k);
    dropBase(state, op.k);
  }
}

function queueOutgoing(state            , device        , now        , options              ) {
  const { maxPayloadBytes, writeDeadline } = options;
  if (writeDeadline) {
    const expired = new Set(state.outbox.filter((op) => (writeDeadline(op.k, op.v) ?? Infinity) <= now));
    discardUnsent(state, [...expired]);
    state.outbox = state.outbox.filter((op) => !expired.has(op));
  }
  if (!state.outbox.length) return 0;
  if (maxPayloadBytes === undefined) {
    appendOutgoing(state, device, now, state.outbox, false);
    state.outbox = [];
    return 0;
  }
  const budget = maxPayloadBytes - 1024;
  const sizes = state.outbox.map((op) => utf8Size(JSON.stringify(op)) + 1);
  let ops                 = [];
  let bytes = 0;
  let skipped = 0;
  for (const [index, op] of state.outbox.entries()) {
    const size = sizes[index] ;
    if (size > budget) {
      if (own(state.records, op.k)?.h === op.h) {
        putOwn((state.skippedOversized ??= Object.create(null)), op.k, op.h);
        skipped++;
      }
      continue;
    }
    if (bytes + size > budget) {
      appendOutgoing(state, device, now, ops, true);
      ops = [];
      bytes = 0;
    }
    ops.push(op);
    bytes += size;
  }
  if (ops.length) appendOutgoing(state, device, now, ops, true);
  state.outbox = [];
  return skipped;
}

                                        

function outgoingLookup(state            , transport           , scope        , removed = false) {
  const logs = new Map                ();
  const logKey = (device        , seq        ) => `${device}\n${seq}`;
  const snapshots = new Map                ();
  const inspected = new Set(state.recoveryInspected);
  const known = new Set(inspected);
  let read = false;
  let pending = false;
  const indexSnapshot = (vector                        ) => {
    for (const [device, seq] of Object.entries(vector)) {
      if (seq > (snapshots.get(device) ?? 0)) snapshots.set(device, seq);
    }
  };
  for (const [id, entry] of Object.entries(state.files)) {
    if (entry.k === "bad") continue;
    known.add(id);
    if (entry.k === "log" && entry.s !== undefined) logs.set(logKey(entry.d, entry.s), id);
    if (entry.k === "snapshot" && entry.vv) indexSnapshot(entry.vv);
  }
  const match = (file         )                            => {
    const logId = logs.get(logKey(file.device, file.seq));
    if (logId !== undefined) return { logId };
    return (snapshots.get(file.device) ?? 0) >= file.seq ? {} : undefined;
  };
  return async (file         )                                            => {
    const cached = match(file);
    if (cached) return cached;
    if (!read) {
      read = true;
      try {
        const listing = await transport.read(scope, [...known], "recovery");
        const present = new Set(listing.present);
        for (const id of inspected) if (!present.has(id)) inspected.delete(id);
        const unreadable = new Set([...listing.pending, ...listing.damaged.map(({ id }) => id)]);
        pending = unreadable.size > 0;
        for (const { id, payload } of listing.files) {
          const entry = parseSyncFile(payload);
          if (!entry) {
            pending = true;
            continue;
          }
          if (entry.kind === "log") logs.set(logKey(entry.device, entry.seq), id);
          else indexSnapshot(entry.vv);
          if (present.has(id) && !unreadable.has(id) && !state.journal?.some((batch) =>
            entry.kind === "log"
              ? entry.device === batch.device && entry.seq === batch.seq
              : (own(entry.vv, batch.device) ?? 0) >= batch.seq
          )) inspected.add(id);
        }
        if (inspected.size) state.recoveryInspected = [...inspected];
        else delete state.recoveryInspected;
      } catch (error) {
        if (!(error instanceof Error) || error.name === "AbortError" || (!removed && error.name !== "TimeoutError")) throw error;
        pending = true;
      }
    }
    return match(file) ?? (pending ? null : undefined);
  };
}

function finishOutgoing(state            , file         , { logId }               , bytes        , now        ) {
  if (logId !== undefined) {
    state.files[logId] = { d: file.device, k: "log", s: file.seq, at: file.at, b: bytes };
  }
  markApplied(state, file.device, file.seq);
  see(state, file.device, now);
}

async function recoverRemovedOutgoing(state            , transport           , scope        , now        , discard                          , discardAbsent         , onOutgoingRecovery                         ) {
  const remaining            = [];
  const absent                 = [];
  const landed                                            = [];
  const findOutgoing = outgoingLookup(state, transport, scope, true);
  for (const file of state.journal ?? []) {
    const dropped = file.ops.filter((op) => discard(op.k));
    if (!dropped.length) {
      remaining.push(file);
      continue;
    }
    const match = await findOutgoing(file);
    if (match === null || (match === undefined && !discardAbsent)) {
      remaining.push(file);
    } else if (match === undefined) {
      absent.push(...dropped);
      const ops = file.ops.filter((op) => !discard(op.k));
      if (ops.length) remaining.push({ ...file, ops });
    } else landed.push({ file, match });
  }
  if (!absent.length && !landed.length) return false;
  discardUnsent(state, absent);
  for (const { file, match } of landed) {
    finishOutgoing(state, file, match, JSON.stringify(file).length, now);
    onOutgoingRecovery(file);
  }
  if (remaining.length) state.journal = remaining;
  else {
    delete state.journal;
    delete state.recoveryInspected;
  }
  return true;
}

async function flush(state            , transport           , scope        , device        , time                         , options               = {}) {
  const now = typeof time === "number" ? () => time : time;
  const previousSeq = state.seq;
  const skipped = queueOutgoing(state, device, now(), options);
  if (skipped) options.countOversized?.(skipped);
  if (!state.journal?.length) return;
  if (options.persist) {
    await options.persist(state.journal);
    settleDurable(state);
  }
  const { writeDeadline, onOutgoingRecovery } = options;
  let findOutgoing                                                = undefined;
  for (let index = 0; index < state.journal.length;) {
    let file = state.journal[index] ;
    let payload = JSON.stringify(file);
    let match                       = null;
    let checkedCarrier = file.seq > previousSeq;
    let rejectedAt = -Infinity;
    while (match === null) {
      const at = Math.max(now(), rejectedAt);
      const expired = new Set                        ();
      let notAfter = Infinity;
      if (writeDeadline) {
        for (const op of file.ops) {
          const deadline = writeDeadline(op.k, op.v);
          if (deadline === undefined) continue;
          if (deadline <= at) expired.add(op);
          else if (deadline < notAfter) notAfter = deadline;
        }
      }
      if (expired.size) {
        if (!checkedCarrier) {
          const landed = await (findOutgoing ??= outgoingLookup(state, transport, scope))(file);
          if (landed === null) break;
          match = landed ?? null;
          if (landed) onOutgoingRecovery?.(file);
          checkedCarrier = true;
          continue;
        }
        file = { ...file, ops: file.ops.filter((op) => !expired.has(op)) };
        state.journal[index] = file;
        discardUnsent(state, [...expired]);
        await options.persist?.(state.journal);
        payload = JSON.stringify(file);
        continue;
      }
      const id = await transport.write(scope, payload, Number.isFinite(notAfter) ? notAfter : undefined);
      if (id !== null) {
        match = { logId: id };
      } else {
        if (!Number.isFinite(notAfter)) throw new Error("[sync] carrier write returned no file ID");
        rejectedAt = notAfter;
      }
    }
    if (match === null) {
      index++;
      continue;
    }
    finishOutgoing(state, file, match, payload.length, now());
    state.journal.splice(index, 1);
    if (state.journal.length) options.checkpointOutgoing?.();
  }
  if (state.journal.length) return;
  delete state.journal;
  delete state.recoveryInspected;
  settleDurable(state);
}

});
__define("packages/sync/src/syncFile.ts", function (exports, __require) {
  __export(exports, "parseSyncFile", () => parseSyncFile);
  __export(exports, "ingestOrder", () => ingestOrder);
                                                                       

const isObject = (v         )                               => typeof v === "object" && v !== null && !Array.isArray(v);
const isCount = (v         )              => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
const isTime = (v         )              => typeof v === "number" && Number.isFinite(v);
const isMapOf = (v         , item                         ) => isObject(v) && Object.values(v).every(item);
const isOrigin = (v         ) => Array.isArray(v) && v.length === 2 && typeof v[0] === "string" && isCount(v[1]);
const isValue = (o                         ) => Object.prototype.hasOwnProperty.call(o, "v") && o.v !== undefined;
const isOp = (v         ) => isObject(v) && typeof v.k === "string" && typeof v.h === "string" && isValue(v);
const isRecord = (v         ) => isObject(v) && typeof v.h === "string" && isOrigin(v.o) && isValue(v);

function parseSyncFile(payload        )                  {
  let file         ;
  try {
    file = JSON.parse(payload);
  } catch {
    return null;
  }
  if (!isObject(file) || file.v !== 1 || typeof file.device !== "string" || !isTime(file.at)) return null;
  if (file.kind === "log") return isCount(file.seq) && Array.isArray(file.ops) && file.ops.every(isOp) ? (file           ) : null;
  if (file.kind === "snapshot") {
    return isMapOf(file.vv, isCount) && isMapOf(file.seen, isTime) && isMapOf(file.records, isRecord) ? (file                ) : null;
  }
  return null;
}

const vvTotal = (vv                        ) => Object.values(vv).reduce((total, seq) => total + BigInt(seq), 0n);
const ascending =                            (a   , b   ) => (a < b ? -1 : a > b ? 1 : 0);

function ingestOrder(a                                , b                                ) {
  if (a.file.kind !== b.file.kind) return a.file.kind === "snapshot" ? -1 : 1;
  if (a.file.kind === "log" || b.file.kind === "log") return 0;
  return ascending(vvTotal(a.file.vv), vvTotal(b.file.vv)) || a.file.at - b.file.at || ascending(a.file.device, b.file.device) || ascending(a.id, b.id);
}

});
__define("packages/sync/src/fileHealth.ts", function (exports, __require) {
  __export(exports, "deferredFiles", () => deferredFiles);
const deferred = new WeakMap                                 ();

function deferredFiles(state            , now        ) {
  let files = deferred.get(state);
  if (!files) deferred.set(state, files = new Map());
  for (const [id, at] of files) if (now >= at) files.delete(id);
  return files;
}
  __export(exports, "noteFileHealth", () => noteFileHealth);
  __export(exports, "holdsBack", () => holdsBack);
  __export(exports, "pullSettled", () => pullSettled);
                                                  

                                                                                                     

function noteFileHealth(state            , files             , now        , giveUp        ) {
  const setAside = (id        ) => state.files[id]?.k === "bad";
  for (const id of files.read) delete state.damaged[id];
  for (const id of files.unreadable) {
    if (setAside(id)) continue;
    const since = Math.min(state.damaged[id] ?? now, now);
    if (now - since > giveUp) {
      state.files[id] = { d: "", k: "bad", at: now };
      delete state.damaged[id];
    } else {
      state.damaged[id] = since;
    }
  }
  for (const id of Object.keys(state.damaged)) if (!files.present.has(id)) delete state.damaged[id];
  const pending = files.pending.filter((id) => !setAside(id));
  state.pending = pending.length;
  if (pending.length) state.pendingSince = Object.fromEntries(pending.map((id) => [id, Math.min(state.pendingSince?.[id] ?? now, now)]));
  else delete state.pendingSince;
}

const holdsBack = (state            , now        , window        ) =>
  Object.keys(state.damaged).length > 0 || Object.values(state.pendingSince ?? {}).some((at) => now - at <= window);

const pullSettled = (state            ) =>
  state.pending === 0 && Object.keys(state.damaged).length === 0 && !Object.values(state.files).some((f) => f.k === "bad");

});
__define("packages/sync/src/applyBatches.ts", function (exports, __require) {
  __export(exports, "ABSENT", () => ABSENT);
  __export(exports, "UNSEEN_KEPT_MS", () => UNSEEN_KEPT_MS);
  __export(exports, "launchOf", () => launchOf);
  __export(exports, "isApplyBatch", () => isApplyBatch);
  __export(exports, "validBatches", () => validBatches);
  __export(exports, "writeAhead", () => writeAhead);
  __export(exports, "cancelIfRaced", () => cancelIfRaced);
  __export(exports, "settleOwedRetirements", () => settleOwedRetirements);
  __export(exports, "finishBatch", () => finishBatch);
  __export(exports, "finishWriteAhead", () => finishWriteAhead);
  __export(exports, "startApplying", () => startApplying);
  __export(exports, "queueRecovered", () => queueRecovered);
  __export(exports, "awaitsRecovery", () => awaitsRecovery);
  __export(exports, "countReapplied", () => countReapplied);
  __export(exports, "failedTargets", () => failedTargets);
  __export(exports, "takeReapplied", () => takeReapplied);
const { canonical } = __require("packages/sync/src/canon.ts");
const { visible } = __require("packages/sync/src/scopeKeys.ts");
const { own, putOwn } = __require("packages/sync/src/scopeState.ts");

const ABSENT = "null";
const NATIVE_SAVE_MS = 30_000;
const UNSEEN_KEPT_MS = 86_400_000;

const thisLaunch = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
const steadyNow = () => (typeof performance !== "undefined" ? performance.now() : Date.now());

const launchOf = (options               = {}) => options.launch ?? thisLaunch;
const monotonicOf = (options               = {}) => (options.monotonic ?? steadyNow)();

function isJsonOrNull(v         ) {
  if (v === null) return true;
  if (typeof v !== "string") return false;
  try {
    JSON.parse(v);
    return true;
  } catch {
    return false;
  }
}
const isStep = (v         ) => Array.isArray(v) && v.length === 2 && isJsonOrNull(v[0]) && isJsonOrNull(v[1]);
const isFiniteNumber = (v         )              => typeof v === "number" && Number.isFinite(v);

function isApplyBatch(v         )                  {
  if (typeof v !== "object" || v === null || Array.isArray(v)) return false;
  const b = v                           ;
  if (!isFiniteNumber(b.id) || typeof b.p !== "string" || typeof b.l !== "string" || !isFiniteNumber(b.at)) return false;
  if (b.done !== undefined && !isFiniteNumber(b.done)) return false;
  if ([b.r, b.f, b.ok].some((flag) => flag !== undefined && flag !== 1)) return false;
  if (b.cut !== undefined && !(Array.isArray(b.cut) && b.cut.every((key) => typeof key === "string"))) return false;
  return typeof b.k === "object" && b.k !== null && !Array.isArray(b.k) && Object.values(b.k).every(isStep);
}

const validBatches = (v         )               => (Array.isArray(v) ? v.filter(isApplyBatch) : []);

                                    

function heldSteps(state            , prefix        , options              ) {
  const launch = launchOf(options);
  const held = new Map                                           ();
  const failed = (state.applying ?? []).filter((b) => b.f && b.l === launch && b.p === prefix).sort((a, z) => a.id - z.id);
  for (const batch of failed) for (const [key, step] of Object.entries(batch.k)) held.set(key, { batch, step });
  return held;
}

function noteBatch(state            , prefix        , keys                  , now        , options              )                                                  {
  const view = visible(state, prefix);
  const held = heldSteps(state, prefix, options);
  const covered = new Map                    ();
  const k                  = {};
  let noted = false;
  for (const key of keys) {
    if (!key.startsWith(prefix)) continue;
    const from = own(state.base, key);
    const to = view.has(key) ? canonical(view.get(key)) : ABSENT;
    if ((from ?? ABSENT) === to && !awaitsRecovery(state, key)) continue;
    const step       = [from ?? null, to === ABSENT ? null : to];
    const prior = held.get(key);
    if (prior && prior.step[0] === step[0] && prior.step[1] === step[1]) {
      covered.set(prior.batch, (covered.get(prior.batch) ?? 0) + 1);
      continue;
    }
    putOwn(k, key, step);
    noted = true;
  }
  const heldBatches = [...covered.entries()].map(([batch, count]) => ({ batch, complete: count === Object.keys(batch.k).length }));
  if (!noted) return { batch: null, held: heldBatches };
  const batches = (state.applying ??= []);
  const id = Math.max(now, ...batches.map((b) => b.id + 1));
  const batch             = { id, p: prefix, l: launchOf(options), at: now, k };
  batches.push(batch);
  return { batch, held: heldBatches };
}

function dropBatch(state            , batch            ) {
  state.applying = state.applying?.filter((b) => b !== batch);
  if (!state.applying?.length) delete state.applying;
}

                                                                 
                                                                                          

async function writeAhead(state            , prefix        , keys                  , now        , options               = {})                      {
  const persist = options.persistApplying;
  if (!persist) return { batch: null, held: [], failed: false };
  const { batch, held } = noteBatch(state, prefix, keys, now, options);
  if (!batch) return { batch: null, held, failed: false };
  try {
    await persist(batch);
    return { batch, held, failed: false };
  } catch (error) {
    console.warn(`[sync] couldn't journal what ${prefix} is about to apply`, error);
    dropBatch(state, batch);
    return { batch: null, held, failed: true };
  }
}

const owedRetirements = new WeakMap                          ();

async function retire(state            , batch            , options              ) {
  try {
    await options.persistApplying?.({ ...batch, k: {} });
  } catch (error) {
    owedRetirements.set(state, [...(owedRetirements.get(state) ?? []).filter((b) => b.id !== batch.id), batch]);
    throw error;
  }
}

async function cancelIfRaced(state            , batch                   , raced             , options               = {})                   {
  if (!batch || !Object.keys(batch.k).some((key) => raced.has(key))) return false;
  dropBatch(state, batch);
  await retire(state, batch, options);
  return true;
}

async function settleOwedRetirements(state            , options               = {}) {
  const owed = owedRetirements.get(state);
  if (!owed?.length) return;
  owedRetirements.delete(state);
  for (const batch of owed) await retire(state, batch, options);
}

function finishBatch(batch                   , applied         , options               = {}) {
  if (!batch) return;
  batch.done = monotonicOf(options);
  if (applied) {
    batch.ok = 1;
    delete batch.f;
  } else batch.f = 1;
}

function finishWriteAhead(ahead                   , applied         , keys             , deferred             , options               = {}) {
  if (!ahead) return;
  finishBatch(ahead.batch, applied, options);
  for (const entry of ahead.held) {
    finishBatch(entry.batch, applied && entry.complete && Object.keys(entry.batch.k).every((key) => keys.has(key) && !deferred.has(key)), options);
  }
}

function dropRepeatedSteps(state            , launch        ) {
  const earlier = (state.applying ?? []).filter((b) => b.l !== launch).sort((a, z) => a.id - z.id);
  const latest = new Map                                           ();
  const split = new Map                                     ();
  const added               = [];
  for (const batch of earlier) {
    for (const [key, step] of Object.entries(batch.k)) {
      const id = `${batch.p}\n${key}`;
      const prior = latest.get(id);
      const alike = prior && !!prior.batch.ok === !!batch.ok && !!prior.batch.r === !!batch.r;
      if (alike && prior.step[0] === step[0] && prior.step[1] === step[1]) {
        if (batch.at > prior.batch.at) {
          const existing = split.get(prior.batch)?.get(batch.at);
          if (!existing && Object.keys(prior.batch.k).length === 1) prior.batch.at = batch.at;
          else {
            let byAt = split.get(prior.batch);
            if (!byAt) split.set(prior.batch, (byAt = new Map()));
            let moved = existing;
            if (!moved) {
              moved = { ...prior.batch, at: batch.at, k: {} };
              byAt.set(batch.at, moved);
              added.push(moved);
            }
            putOwn(moved.k, key, prior.step);
            delete prior.batch.k[key];
            latest.set(id, { batch: moved, step: prior.step });
          }
        }
        delete batch.k[key];
      } else latest.set(id, { batch, step });
    }
  }
  if (added.length) state.applying?.push(...added);
  state.applying = state.applying?.filter((b) => b.l === launch || Object.keys(b.k).length);
}

function startApplying(state            , now        , options               = {}) {
  takeReapplied(state);
  if (!state.applying) return;
  const launch = launchOf(options);
  const steady = monotonicOf(options);
  const saveMs = options.nativeSaveMs ?? NATIVE_SAVE_MS;
  const retrying = new Set(state.unapplied);
  const live = (b            ) => {
    if (b.l === launch && b.f && Object.keys(b.k).some((key) => retrying.has(key))) return true;
    if (b.l === launch) return b.done === undefined || steady - b.done < saveMs;
    return !b.r || now - b.at < UNSEEN_KEPT_MS;
  };
  state.applying = state.applying.filter(live);
  dropRepeatedSteps(state, launch);
  if (!state.applying.length) delete state.applying;
}

                                           
const recovering = new WeakMap                        ();
const reapplied = new WeakMap                    ();

function queueRecovered(state            , keys          ) {
  if (!keys.length) return;
  const queued = new Set(state.unapplied);
  let marks = recovering.get(state);
  if (!marks) recovering.set(state, (marks = { pending: new Set() }));
  for (const key of keys) {
    marks.pending.add(key);
    if (queued.has(key)) continue;
    queued.add(key);
    state.unapplied.push(key);
  }
}

const awaitsRecovery = (state            , key        ) => !!recovering.get(state)?.pending.has(key);

function countReapplied(state            , applied                  , deferred             , changed             ) {
  const marks = recovering.get(state);
  if (!marks?.pending.size) return;
  let count = 0;
  for (const key of applied) {
    if (deferred.has(key) || !marks.pending.delete(key)) continue;
    if (changed.has(key)) count++;
  }
  if (count) reapplied.set(state, (reapplied.get(state) ?? 0) + count);
}

function failedTargets(state            , prefix        , options               = {})                                  {
  const launch = launchOf(options);
  let targets                                  = null;
  for (const batch of state.applying ?? []) {
    if (!batch.f || batch.l !== launch || batch.p !== prefix) continue;
    targets ??= new Map();
    for (const [key, [, to]] of Object.entries(batch.k)) {
      let held = targets.get(key);
      if (!held) targets.set(key, (held = new Set()));
      held.add(to ?? ABSENT);
    }
  }
  return targets;
}

function takeReapplied(state            )         {
  const count = reapplied.get(state) ?? 0;
  reapplied.delete(state);
  return count;
}

});
__define("packages/sync/src/applyRecovery.ts", function (exports, __require) {
  __export(exports, "recoverBatches", () => recoverBatches);
const { canonical } = __require("packages/sync/src/canon.ts");
const { ABSENT, launchOf, queueRecovered } = __require("packages/sync/src/applyBatches.ts");
const { dropBase, putBase, visible } = __require("packages/sync/src/scopeKeys.ts");
const { own } = __require("packages/sync/src/scopeState.ts");

                                                                       
                                                                                                        

const nativeJson = (extraction            , key        ) => {
  if (!extraction.values.has(key)) return ABSENT;
  const value = extraction.values.get(key);
  return extraction.json?.(key, value) ?? canonical(value);
};

function setBase(state            , key        , json        ) {
  if (json === ABSENT) dropBase(state, key);
  else putBase(state, key, json);
}

function chainsOf(batches              , skip                          ) {
  const chains = new Map                ();
  let at = -1;
  let lastId                    ;
  for (const batch of batches) {
    if (batch.id !== lastId) {
      at++;
      lastId = batch.id;
    }
    for (const [key, [from, to]] of Object.entries(batch.k)) {
      if (skip(key)) continue;
      let chain = chains.get(key);
      if (!chain) chains.set(key, (chain = []));
      chain.push({ at, from: from ?? ABSENT, to: to ?? ABSENT, partial: !batch.ok });
    }
  }
  return chains;
}

function valueAt(chain        , hypothesis        )         {
  let last                  ;
  for (const step of chain) if (step.at < hypothesis) last = step;
  return last ? last.to : chain[0] .from;
}

const holds = (chain                    , json        ) => !!chain?.some((s) => s.to === json || s.from === json);
const leftOver = (chain        , json        , savesWhole         ) => (!savesWhole || chain.some((s) => s.partial)) && holds(chain, json);

                                                                                                                            

async function tryHypothesis(state            , chains                     , hypothesis        , first            , extractWith                    )                 {
  const overrides = new Map                ();
  for (const [key, chain] of chains) overrides.set(key, valueAt(chain, hypothesis));
  const baseJson = (key        ) => {
    const json = overrides.has(key) ? overrides.get(key)  : own(state.base, key);
    return json === ABSENT ? undefined : json;
  };
  const same = [...overrides].every(([key, json]) => (own(state.base, key) ?? ABSENT) === json);
  const extraction = same || !extractWith ? first : await extractWith(baseJson);
  if (!extraction) return { hypothesis, extraction: first, matches: -1, baseJson };
  let matches = 0;
  for (const [key, chain] of chains) {
    if (extraction.ignore?.(key)) continue;
    if (nativeJson(extraction, key) === valueAt(chain, hypothesis)) matches++;
  }
  return { hypothesis, extraction, matches, baseJson };
}

function keepUnresolved(state            , batches              , resolved             ) {
  const kept               = [];
  for (const batch of state.applying ?? []) {
    if (!batches.includes(batch)) {
      kept.push(batch);
      continue;
    }
    const left = Object.entries(batch.k).filter(([key]) => !resolved.has(key));
    const cut = Object.keys(batch.k).filter((key) => resolved.has(key));
    if (left.length) kept.push({ ...batch, r: 1, ...(cut.length ? { cut: [...(batch.cut ?? []), ...cut] } : {}), k: Object.fromEntries(left) });
  }
  if (kept.length) state.applying = kept;
  else delete state.applying;
}

async function recoverBatches(state            , prefix        , first            , extractWith                    , savesWhole         , options               = {})                             {
  const launch = launchOf(options);
  const batches = (state.applying ?? []).filter((b) => b.p === prefix && b.l !== launch).sort((a, z) => a.id - z.id);
  if (!batches.length) return first;
  const chains = chainsOf(batches, (key) => !!first.ignore?.(key));
  if (!chains.size) {
    if (batches.some((b) => !b.r)) keepUnresolved(state, batches, new Set());
    return first;
  }
  const steps = new Set(batches.map((b) => b.id)).size;
  let best               = null;
  for (let hypothesis = 0; hypothesis <= steps; hypothesis++) {
    const trial = await tryHypothesis(state, chains, hypothesis, first, extractWith);
    if (trial.matches < 0) return null;
    if (!best || trial.matches > best.matches) best = trial;
  }
  const { extraction, hypothesis, baseJson } = best ;
  const view = visible(state, prefix);
  const sinceRestart = chainsOf((state.applying ?? []).filter((b) => b.p === prefix && b.l === launch), (key) => !chains.has(key));
  const resolved = new Set        ();
  const queue           = [];
  for (const [key, chain] of chains) {
    if (extraction.ignore?.(key)) continue;
    resolved.add(key);
    const actual = nativeJson(extraction, key);
    if (actual !== valueAt(chain, hypothesis) && !leftOver(chain, actual, savesWhole) && !holds(sinceRestart.get(key), actual)) {
      setBase(state, key, baseJson(key) ?? ABSENT);
      continue;
    }
    setBase(state, key, actual);
    const target = view.has(key) ? canonical(view.get(key)) : ABSENT;
    const recordBehind = target !== actual && chain.some((s) => s.from === target) && !chain.some((s) => s.to === target);
    if (recordBehind) continue;
    queue.push(key);
  }
  keepUnresolved(state, batches, resolved);
  queueRecovered(state, queue);
  return extraction;
}

});
__define("packages/sync/src/companion/state.ts", function (exports, __require) {
  __export(exports, "host", () => host);
  __export(exports, "readCarrier", () => readCarrier);
  __export(exports, "loaded", () => loaded);
  __export(exports, "companionLoad", () => companionLoad);
  __export(exports, "companionUnload", () => companionUnload);
  __export(exports, "companionForgetView", () => companionForgetView);
  __export(exports, "companionChangeFolder", () => companionChangeFolder);
  __export(exports, "companionStateUnsaved", () => companionStateUnsaved);
  __export(exports, "save", () => save);
  __export(exports, "viewIsNew", () => viewIsNew);
const { Clock } = __require("packages/sync/src/hlc.ts");
const { canonical } = __require("packages/sync/src/canon.ts");
const { restoreJournal } = __require("packages/sync/src/scope.ts");
const { dropBase, putBase, putRecord } = __require("packages/sync/src/scopeKeys.ts");
const { emptyScope } = __require("packages/sync/src/scopeState.ts");
                                                                                

                    
                 
                        
                                                                    
                                                                     
                                                 
                                                             
                                                         
  

                              
       
                 
                  
                       
                                     
                       
              
                          
                          
                                                 
                               
                                                   
                                             
                                      
                                           
                                
                                          
  

let companion                        = null;
let savedJSON = "";
let savedPrint = "";
let viewJSON = "";

const host = ()       => {
  const h = (globalThis                     ).__host;
  if (!h) throw new Error("the sync host isn't registered");
  return h;
};

async function readCarrier(scope        , known          , mode             )                   {
  const listing = JSON.parse(host().read(scope, JSON.stringify(known), mode))                                                      ;
  if ("error" in listing) throw Object.assign(new Error(listing.error), { name: listing.error });
  return listing;
}

function loaded()                 {
  if (!companion) throw new Error("the companion isn't loaded");
  return companion;
}

const freshState = (device        )                 => ({ v: 1, device, clock: null, scopes: {}, sends: [], acks: [], bookmarks: [], floors: {}, pulled: {} });

function companionLoad(input                                                                                                                                                    ) {
  if (!input.state && !input.fresh) throw new Error("no saved state for this device");
  if (input.state && (input.state.v !== 1 || input.state.device !== input.device || !input.state.scopes || typeof input.state.scopes !== "object")) {
    throw new Error("the saved state belongs to another device or version");
  }
  const state = input.state ?? freshState(input.device);
  state.sends ??= [];
  state.acks ??= [];
  state.bookmarks ??= [];
  state.logins ??= [];
  state.floors ??= {};
  state.pulled ??= {};
  state.scopes ??= {};
  for (const scope of Object.values(state.scopes)) {
    if (!scope.removedRecoveryInspected) continue;
    scope.recoveryInspected ??= scope.removedRecoveryInspected;
    delete scope.removedRecoveryInspected;
  }
  state.visited ??= {};
  state.due ??= {};
  state.removals ??= {};
  state.ghosts ??= [];
  state.sent ??= {};
  for (const id of input.ghosts ?? []) if (id !== input.device && !state.ghosts.some((g) => g.id === id)) state.ghosts.push({ id, since: Date.now() });
  const clock = new Clock(input.device, state.clock);
  let restored = false;
  for (const [scope, batches] of Object.entries(input.journal ?? {})) {
    const mine = (Array.isArray(batches) ? batches : []).filter((f) => f && f.device === input.device);
    if (!mine.length) continue;
    restoreJournal((state.scopes[scope] ??= emptyScope()), mine, clock, 0);
    restored = true;
  }
  if (restored) state.clock = clock.last;
  companion = state;
  savedJSON = "";
  savedPrint = "";
  viewJSON = "";
  if (input.folder !== undefined && state.folder !== input.folder) {
    try {
      if (!companionChangeFolder({ folder: input.folder }).saved) return { device: state.device, scopes: Object.keys(state.scopes).length, saved: false };
    } catch {
      return { device: state.device, scopes: Object.keys(state.scopes).length, saved: false };
    }
  }
  return { device: state.device, scopes: Object.keys(state.scopes).length, saved: true };
}

function companionUnload() {
  companion = null;
  savedJSON = "";
  savedPrint = "";
  viewJSON = "";
  return true;
}

function companionForgetView() {
  viewJSON = "";
  return true;
}

function companionChangeFolder(input                      ) {
  const c = loaded();
  const clock = new Clock(c.device, c.clock);
  const scopes = Object.fromEntries(Object.entries(c.scopes).map(([name, previous]) => {
    const state = emptyScope();
    restoreJournal(state, (previous.journal ?? []).filter((batch) => batch.device === c.device), clock);
    state.seq = Math.max(state.seq, previous.seq);
    state.outbox = [...previous.outbox];
    for (const [key, stamp] of Object.entries(previous.skippedOversized ?? {})) {
      const record = previous.records[key];
      if (record?.h === stamp) state.outbox.push({ k: key, h: stamp, v: record.v });
    }
    for (const op of state.outbox) {
      clock.observe(op.h);
      putRecord(state, op.k, { h: op.h, v: op.v, o: [c.device, state.seq + 1] });
      if (op.v === null) dropBase(state, op.k);
      else putBase(state, op.k, canonical(op.v));
    }
    return [name, state];
  }));
  const previousJSON = savedJSON;
  const previousPrint = savedPrint;
  const previousView = viewJSON;
  companion = {
    ...c,
    scopes,
    clock: clock.last,
    ...(input?.folder !== undefined ? { folder: input.folder } : {}),
    floors: {},
    pulled: {},
    visited: {},
    due: {},
    removals: {},
  };
  viewJSON = "";
  let saved = false;
  try {
    saved = save(true);
    return { saved };
  } finally {
    if (!saved) {
      companion = c;
      savedJSON = previousJSON;
      savedPrint = previousPrint;
      viewJSON = previousView;
    }
  }
}

function companionStateUnsaved() {
  savedJSON = "";
  savedPrint = "";
  return true;
}

function fingerprint(c                )         {
  const scopes = Object.keys(c.scopes)
    .sort()
    .map((name) => {
      const s = c.scopes[name] ;
      return [
        name, s.seq, s.journal, s.recoveryInspected, s.outbox.length, Object.keys(s.files).length,
        s.pending, Object.keys(s.damaged).length, s.unapplied.length, s.joined, s.vv, s.extra, s.seen, s.skippedOversized,
      ];
    });
  return JSON.stringify([c.folder, c.clock, scopes, c.sends, c.acks, c.bookmarks, c.logins, c.floors, c.pulled, c.visited, c.due, c.removals, c.ghosts, c.sent, c.publishedSends]);
}

function save(force = false)          {
  const c = loaded();
  const print = fingerprint(c);
  if (!force && savedJSON && print === savedPrint) return true;
  const json = JSON.stringify(c);
  if (json === savedJSON) {
    savedPrint = print;
    return true;
  }
  const seqs = Object.fromEntries(Object.entries(c.scopes).map(([scope, s]) => [scope, s.seq]));
  savedPrint = "";
  if (host().saveState(json, JSON.stringify(seqs)) !== "ok") return false;
  savedJSON = json;
  savedPrint = print;
  return true;
}

function viewIsNew(json        )          {
  if (json === viewJSON) return false;
  viewJSON = json;
  return true;
}

});
__define("packages/sync/src/companion/cycle.ts", function (exports, __require) {
  __export(exports, "runCompanionCycle", () => runCompanionCycle);
  __export(exports, "companionView", () => companionView);
  __export(exports, "companionSend", () => companionSend);
  __export(exports, "companionRemovalsDone", () => companionRemovalsDone);
  __export(exports, "companionAcknowledge", () => companionAcknowledge);
  __export(exports, "companionAddBookmark", () => companionAddBookmark);
  __export(exports, "companionRemoveBookmark", () => companionRemoveBookmark);
const { Clock } = __require("packages/sync/src/hlc.ts");
const { pullSettled } = __require("packages/sync/src/fileHealth.ts");
const { recoverRemovedOutgoing } = __require("packages/sync/src/outgoing.ts");
const { syncScope, visible } = __require("packages/sync/src/scope.ts");
const { emptyScope } = __require("packages/sync/src/scopeState.ts");
const { bookmarksAdapter, deviceAdapter, deviceTabsAdapter, historyAdapter, historyExpired, HISTORY_WINDOW_MS, isWebUrl, sendsAdapter, sendDeadline } = __require("packages/sync/src/companion/adapters.ts");
const { fromLegacyUrl } = __require("packages/sync/src/companion/legacy.ts");
const { pruneQueuedLogins, queuedLogins } = __require("packages/sync/src/companion/saves.ts");
const { buildView, dataOwner, defaultProfileId, liveProfiles } = __require("packages/sync/src/companion/view.ts");
const { host, loaded, readCarrier, save, viewIsNew } = __require("packages/sync/src/companion/state.ts");
const { forgetOldSends, noteRecoveredSends } = __require("packages/sync/src/companion/sendState.ts");

                                                    

                          
               
               
                     
                             
                           
                               
                        
  

                                                                                                                          
                                                                        

                    
                      
              
                       
                            
                      
                    
                  
                  
                     
                                            
                 
  

const APP = "app";
const GHOST_MS = 30 * 86_400_000;

const oversizedKinds = new Map([
  ["tabs", "tab list"],
  ["h", "history item"],
  ["bm", "bookmark"],
  ["send", "sent tab"],
  ["dev", "device"],
]);

function oversizedByKind(scopes                            )                         {
  const counts                         = {};
  for (const scope of scopes) {
    if (!scope) continue;
    for (const [key, stamp] of Object.entries(scope.skippedOversized ?? {})) {
      if (scope.records[key]?.h !== stamp) continue;
      const kind = oversizedKinds.get(key.slice(0, key.indexOf(":"))) ?? "item";
      counts[kind] = (counts[kind] ?? 0) + 1;
    }
  }
  return counts;
}

function removalsOf(c                )            {
  const fallback = defaultProfileId(liveProfiles(c.scopes[APP]));
  return Object.entries(c.removals ?? {})
    .filter(([, urls]) => urls.length)
    .sort(([a], [z]) => (a < z ? -1 : 1))
    .map(([profile, urls]) => ({ profile, urls: [...urls].sort(), unassigned: profile === fallback }));
}

const dueOf = (c                ) => [...new Set(Object.values(c.due ?? {}).flatMap((urls) => Object.keys(urls)))].sort();
const profileScope = (syncId        ) => `p:${syncId}`;

const transport            = {
  read: readCarrier,
  write: async (scope, payload, notAfterMs) => host().write(scope, payload, notAfterMs) || null,
  remove: async (scope, ids) => {
    host().remove(scope, JSON.stringify(ids));
  },
};

const persistJournal =
  (scope        ) =>
  async (batches           )                => {
    if (host().persistJournal(scope, JSON.stringify(batches.map((batch) => JSON.stringify(batch)))) !== "ok") throw new Error("couldn't save the sync journal");
  };

const scopeOptions = (scope        , profile         , driveOptions              )               => ({
  ...driveOptions,
  persist: persistJournal(scope),
  compactAfterFiles: Infinity,
  ...(profile ? { expired: historyExpired, writeDeadline: sendDeadline } : {}),
});

function dropFrom                                          (list     , scope        , keys             )      {
  return keys.size ? list.filter((x) => x.scope !== scope || !keys.has(x.key)) : list;
}

function profileOf(profiles             , fallback               , p                           )                {
  if (p && profiles.has(p)) return p;
  return fallback;
}

async function runCompanionCycle(input            )                       {
  const c = loaded();
  const now = () => input.now ?? Number(host().now?.() ?? Date.now());
  const empty = { received: [], historyRemoved: removalsOf(c), visitsDue: dueOf(c), published: 0, changed: 0, pending: 0 };
  const status = host().chainStatus()               ;
  if (status !== "ok") return { status, ...empty, saved: save(false) };
  const clock = new Clock(c.device, c.clock, now);
  const device = c.device;
  const retiring = !!input.retiring;
  let published = 0;
  let changed = 0;
  let pending = 0;
  let oversized = 0;
  let recovered = false;
  const checkpointOutgoing = input.drivePayloadBytes === undefined ? undefined : () => {
    c.clock = clock.last;
    if (!save(true)) throw new Error("couldn't checkpoint the Google Drive sync journal");
  };
  const onOutgoingRecovery = (file         ) => noteRecoveredSends(c, file, now());
  const driveOptions               = {
    maxPayloadBytes: input.drivePayloadBytes,
    checkpointOutgoing,
    onOutgoingRecovery,
    countOversized: (count) => { oversized += count; },
  };
  const run = async (scope        , adapters           , profile         ) => {
    const state = (c.scopes[scope] ??= emptyScope());
    const options = scopeOptions(scope, profile, driveOptions);
    const passes = retiring && !state.joined ? 2 : 1;
    let remaining = 0;
    for (let pass = 0; pass < passes; pass++) {
      const result = await syncScope({ scope, state, transport, adapters, clock, device, now, options });
      published += result.published;
      changed += result.changed;
      remaining = result.pending;
    }
    pending += remaining;
    state.unapplied = state.unapplied.filter((k) => adapters.some((a) => k.startsWith(a.prefix)));
    c.pulled[scope] = true;
    return state;
  };

  c.ghosts = (c.ghosts ?? []).filter((g) => now() - g.since < GHOST_MS);
  const ghosts = c.ghosts.map((g) => g.id);
  const app = await run(APP, [deviceAdapter(device, input.name, retiring, ghosts)], false);
  pruneQueuedLogins(c, app, now());
  if (retiring) {
    for (const scope of Object.keys(c.scopes).filter((s) => s.startsWith("p:"))) await run(scope, [deviceTabsAdapter(device, input.name, [], true, ghosts), queuedLogins(c, scope)], true);
  } else {
    const profiles = liveProfiles(app);
    const ids = new Set(profiles.keys());
    const fallback = defaultProfileId(profiles);
    const owner = new Map([...ids].map((id) => [id, dataOwner(app, id)]));
    const tabsOf = new Map                    ();
    for (const t of input.tabs ?? []) {
      const p = profileOf(ids, fallback, t.p);
      if (!p) continue;
      const list = tabsOf.get(p);
      if (list) list.push(t);
      else tabsOf.set(p, [t]);
    }
    const visitsOf = new Map                                        ();
    const visited = (c.visited ??= {});
    const removing = new WeakMap                       ();
    for (const v of input.visits ?? []) {
      const p = profileOf(ids, fallback, v.p);
      if (!p || typeof v.u !== "string" || !Array.isArray(v.vt)) continue;
      const o = owner.get(p) ?? p;
      const list = visitsOf.get(o);
      if (list) list.push({ ...v, p });
      else visitsOf.set(o, [{ ...v, p }]);
      const newest = v.vt.reduce((m, t) => (Number.isFinite(t) ? Math.max(m, t) : m), -Infinity);
      const mine = (visited[profileScope(o)] ??= {});
      if (Number.isFinite(newest) && newest > (mine[v.u] ?? -Infinity)) mine[v.u] = newest;
    }
    for (const id of [...ids].sort()) {
      const scope = profileScope(id);
      const ownsData = owner.get(id) === id;
      const floors = (c.floors[scope] ??= {});
      for (const [url, at] of Object.entries(floors)) if (at < now() - HISTORY_WINDOW_MS) delete floors[url];
      const mine = (visited[scope] ??= {});
      for (const [url, at] of Object.entries(mine)) if (at < now() - HISTORY_WINDOW_MS) delete mine[url];
      let extracts = 0;
      const state = (c.scopes[scope] ??= emptyScope());
      const adapters            = [
        deviceTabsAdapter(device, input.name, input.tabs ? (tabsOf.get(id) ?? []) : null, false, ghosts),
        sendsAdapter({
          scope,
          sends: () => c.sends,
          acks: () => c.acks,
          drop: (s, keys) => {
            c.sends = dropFrom(c.sends, s, keys);
            c.acks = dropFrom(c.acks, s, keys);
          },
        }),
        ...(ownsData
          ? [
              historyAdapter({
                visits: visitsOf.get(id) ?? [],
                profiles: [...ids].filter((p) => owner.get(p) === id).sort(),
                state,
                floors,
                visited: mine,
                due: (url) => {
                  (c.due [scope] ??= {})[url] = true;
                },
                removed: (p, url) => {
                  const list = (c.removals [p] ??= []);
                  let listed = removing.get(list);
                  if (!listed) removing.set(list, (listed = new Set(list)));
                  if (listed.has(url)) return;
                  listed.add(url);
                  list.push(url);
                },
                ready: () => !!input.visits && (!!c.pulled[scope] || ++extracts > 1),
              }),
              bookmarksAdapter({
                scope,
                state,
                ops: () => c.bookmarks,
                drop: (s, keys) => {
                  c.bookmarks = dropFrom(c.bookmarks, s, keys);
                },
              }),
              queuedLogins(c, scope),
            ]
          : []),
      ];
      await run(scope, adapters, true);
      if (!Object.keys(floors).length) delete c.floors[scope];
      if (!Object.keys(mine).length) delete visited[scope];
    }
    if (app.joined) {
      const discardAbsent = pullSettled(app);
      for (const [scope, state] of Object.entries(c.scopes)) {
        if (!state.journal?.length || !scope.startsWith("p:") || ids.has(scope.slice(2))) continue;
        const settled = await recoverRemovedOutgoing(state, transport, scope, now(), (key) => key.startsWith("send:"), discardAbsent, onOutgoingRecovery);
        recovered ||= settled;
      }
    }
    const fetched = new Set(input.fetchedDue ?? []);
    for (const [scope, urls] of Object.entries(c.due ?? {})) {
      for (const url of Object.keys(urls)) if (fetched.has(url) || !(url in (visited[scope] ?? {}))) delete urls[url];
      if (!Object.keys(urls).length) delete c.due [scope];
    }
  }
  c.clock = clock.last;
  forgetOldSends(c, now());

  const received             = [];
  if (!retiring) {
    const acked = new Set(c.acks.map((a) => `${a.scope}\n${a.key}`));
    const names = new Map([...visible(app, "dev:")].map(([k, v]) => [k.slice(4), typeof (v                   )?.n === "string" ? ((v                 ).n          ) : null]));
    for (const id of liveProfiles(app).keys()) {
      const scope = profileScope(id);
      const state = c.scopes[scope];
      if (!state) continue;
      for (const [k, v] of visible(state, "send:")) {
        const s = v              ;
        if (!s || s.to !== device || s.from === device || acked.has(`${scope}\n${k}`)) continue;
        if (typeof s.u !== "string" || !isWebUrl(s.u)) {
          c.acks.push({ scope, key: k });
          continue;
        }
        received.push({ profile: id, key: k, u: s.u, t: typeof s.t === "string" ? s.t : "", from: String(s.from ?? ""), fromName: names.get(String(s.from)) ?? null, at: Number(s.at) || 0 });
      }
    }
    received.sort((a, z) => a.at - z.at || (a.key < z.key ? -1 : 1));
  }

  const skippedOversized = input.drivePayloadBytes !== undefined && !retiring
    ? oversizedByKind([app, ...[...liveProfiles(app).keys()].map((id) => c.scopes[profileScope(id)])])
    : undefined;
  const out              = {
    status,
    received,
    historyRemoved: removalsOf(c),
    visitsDue: dueOf(c),
    published,
    changed,
    pending,
    ...(oversized ? { oversized } : {}),
    ...(skippedOversized && Object.keys(skippedOversized).length ? { skippedOversized } : {}),
    saved: save(recovered || published > 0 || changed > 0),
  };
  if (!retiring) {
    const view = buildView(c.scopes, device);
    if (viewIsNew(JSON.stringify(view))) out.view = view;
  }
  return out;
}

function companionView()       {
  const c = loaded();
  const view = buildView(c.scopes, c.device);
  viewIsNew(JSON.stringify(view));
  return view;
}

const scopeFor = (profile        ) => profileScope(dataOwner(loaded().scopes[APP], profile));
const isLive = (profile        ) => liveProfiles(loaded().scopes[APP]).has(profile);
const refused = { saved: false, refused: true }         ;

function companionSend(input                                                                                ) {
  const c = loaded();
  if (!isLive(input.profile)) return refused;
  const key = `send:${input.key}`;
  const sent = forgetOldSends(c, input.at);
  const known = key in sent || c.publishedSends?.[key] !== undefined || c.sends.some((s) => s.key === key);
  sent[key] ??= input.at;
  if (!known) {
    c.sends.push({ scope: profileScope(input.profile), key, value: { u: input.u, t: input.t, to: input.to, from: c.device, at: input.at } });
  }
  return { saved: save(true) };
}

function companionRemovalsDone(input                                                  ) {
  const c = loaded();
  for (const { profile, urls } of input.items) {
    const done = new Set(urls);
    const left = (c.removals?.[profile] ?? []).filter((url) => !done.has(url));
    if (left.length) c.removals [profile] = left;
    else delete c.removals?.[profile];
  }
  return { saved: save(true) };
}

function companionAcknowledge(input                                               ) {
  const c = loaded();
  for (const { profile, key } of input.items) {
    const scope = profileScope(profile);
    if (!c.acks.some((a) => a.scope === scope && a.key === key)) c.acks.push({ scope, key });
  }
  return { saved: save(true) };
}

function hasBookmarkFor(c                , scope        , url        ) {
  const removing = new Set(c.bookmarks.filter((o) => o.scope === scope && o.op === "remove").map((o) => `bm:${o.key}`));
  if (c.bookmarks.some((o) => o.scope === scope && o.op === "add" && o.value.u === url)) return true;
  const state = c.scopes[scope];
  if (!state) return false;
  for (const [key, value] of visible(state, "bm:")) {
    const bookmark = value                        ;
    if (!removing.has(key) && bookmark?.k === "u" && typeof bookmark.u === "string" && fromLegacyUrl(bookmark.u) === url) return true;
  }
  return false;
}

function companionAddBookmark(input                                                                    ) {
  const c = loaded();
  if (!isLive(input.profile)) return refused;
  const scope = scopeFor(input.profile);
  if (hasBookmarkFor(c, scope, input.u)) return { saved: true, existing: true };
  if (!c.bookmarks.some((o) => o.scope === scope && o.key === input.key)) {
    c.bookmarks.push({ scope, op: "add", key: input.key, value: { k: "u", p: "other", t: input.t, u: input.u, a: input.at } });
  }
  return { saved: save(true), existing: false };
}

function companionRemoveBookmark(input                                  ) {
  const c = loaded();
  if (!isLive(input.profile)) return refused;
  const scope = scopeFor(input.profile);
  c.bookmarks = c.bookmarks.filter((o) => !(o.scope === scope && o.key === input.key));
  c.bookmarks.push({ scope, op: "remove", key: input.key });
  return { saved: save(true) };
}

});
__define("packages/sync/src/companion/adapters.ts", function (exports, __require) {
  __export(exports, "DAY_MS", () => DAY_MS);
  __export(exports, "HISTORY_WINDOW_MS", () => HISTORY_WINDOW_MS);
  __export(exports, "SEND_LIFETIME_MS", () => SEND_LIFETIME_MS);
  __export(exports, "MAX_DEVICE_TABS", () => MAX_DEVICE_TABS);
  __export(exports, "MAX_VISIT_TIMES", () => MAX_VISIT_TIMES);
  __export(exports, "isWebUrl", () => isWebUrl);
  __export(exports, "sendDeadline", () => sendDeadline);
  __export(exports, "historyExpired", () => historyExpired);
  __export(exports, "lastVisitOf", () => lastVisitOf);
  __export(exports, "dayOf", () => dayOf);
  __export(exports, "deviceAdapter", () => deviceAdapter);
  __export(exports, "deviceTabsAdapter", () => deviceTabsAdapter);
  __export(exports, "historyAdapter", () => historyAdapter);
  __export(exports, "sendsAdapter", () => sendsAdapter);
  __export(exports, "loginsAdapter", () => loginsAdapter);
  __export(exports, "bookmarksAdapter", () => bookmarksAdapter);
const { assignPositions } = __require("packages/sync/src/order.ts");
const { hlcWall } = __require("packages/sync/src/hlc.ts");
const { visible } = __require("packages/sync/src/scope.ts");
                                                                                         
                                                            

                                                                    

const DAY_MS = 86_400_000;
const HISTORY_WINDOW_MS = 90 * DAY_MS;
const SEND_LIFETIME_MS = 7 * DAY_MS;
const MAX_DEVICE_TABS = 30;
const MAX_VISIT_TIMES = 50;
const SAME_VISIT_MS = 1;

                                                                                            

                                                                               
                                                                                   

                                                                            
                                                 
                        
                                                                                                   
                                                 
                                                             
                                                                                                                               

const isWebUrl = (url        ) => /^https?:\/\//i.test(url);

const sendDeadline = (key        , value         ) =>
  key.startsWith("send:") && value !== null ? (value              ).at + SEND_LIFETIME_MS : undefined;

const historyExpired = (key        , value         , now        ) =>
  key.startsWith("h:") && lastVisitOf(value                ) < now - HISTORY_WINDOW_MS;

const lastVisitOf = (v                                 ) => (v && Array.isArray(v.vt) ? v.vt.reduce((m, t) => Math.max(m, t), 0) : 0);

const dayOf = (at        ) => new Date(at).toISOString().slice(0, 10).replaceAll("-", "");

function deviceAdapter(device        , name        , retiring         , ghosts           = [])          {
  const key = `dev:${device}`;
  const old = new Set(ghosts.map((g) => `dev:${g}`));
  return {
    prefix: "dev:",
    extract: (_base, _queued, now) => ({
      values: retiring ? new Map() : new Map([[key, { n: name, k: "phone", f: ["send"], s: dayOf(now) }                      ]]),
      ignore: (k) => k !== key && !old.has(k),
    }),
    apply: () => true,
  };
}

function deviceTabsAdapter(device        , name        , tabs                   , retiring         , ghosts           = [])          {
  const key = `tabs:${device}`;
  const old = new Set(ghosts.map((g) => `tabs:${g}`));
  const ignore = (k        ) => k !== key && !old.has(k);
  return {
    prefix: "tabs:",
    extract: () => {
      if (retiring) return { values: new Map(), ignore };
      if (!tabs) return old.size ? { values: new Map(), ignore: (k) => !old.has(k) } : null;
      const recent = tabs
        .filter((t) => isWebUrl(t.u))
        .sort((a, z) => z.at - a.at)
        .slice(0, MAX_DEVICE_TABS)
        .map((t) => ({ u: t.u, t: t.t }));
      return { values: new Map([[key, { n: name, k: "phone", tabs: recent }                     ]]), ignore };
    },
    apply: () => true,
  };
}

const near = (times          , t        ) => times.some((k) => Math.abs(k - t) <= SAME_VISIT_MS);

function unionTimes(a          , b          )           {
  const out           = [];
  for (const t of [...a, ...b].sort((x, y) => x - y)) if (!out.length || t - out[out.length - 1]  > SAME_VISIT_MS) out.push(t);
  return out.slice(-MAX_VISIT_TIMES);
}

const keptTimes = (times          )           => (times.length > MAX_VISIT_TIMES ? unionTimes(times.filter((t) => Number.isFinite(t)), []) : times);

                       
                                         
                     
                    
                                 
                                  
                             
                                                  
                       
  

function historyAdapter(ctx                )          {
  return {
    prefix: "h:",
    extract: (_base, _queued, now, _known, remote, stamp) => {
      if (!ctx.ready()) return null;
      const since = now - HISTORY_WINDOW_MS;
      const byUrl = new Map                                                                                   ();
      for (const v of ctx.visits) {
        if (!isWebUrl(v.u) || !Array.isArray(v.vt)) continue;
        const entry = byUrl.get(v.u) ?? { title: "", times: [], profiles: new Set(), newest: 0 };
        const times = v.vt.filter((t) => Number.isFinite(t) && t >= since);
        if (!times.length) continue;
        for (const t of times) entry.times.push(t);
        entry.profiles.add(v.p);
        const newest = times.reduce((m, t) => Math.max(m, t), -Infinity);
        if (newest >= entry.newest) {
          entry.newest = newest;
          if (v.t) entry.title = v.t;
        }
        byUrl.set(v.u, entry);
      }
      const values = new Map                 ();
      for (const [url, entry] of byUrl) {
        const key = `h:${url}`;
        const known = remote(key)                                   ;
        if (known === null) {
          const h = stamp(key);
          const deletedAt = Math.min(h ? hlcWall(h) : 0, now);
          if (deletedAt > (ctx.floors[url] ?? -Infinity)) ctx.floors[url] = deletedAt;
        }
        const floor = ctx.floors[url] ?? -Infinity;
        const local = unionTimes([], entry.times.filter((t) => t > floor));
        if (!local.length) {
          for (const p of entry.profiles) ctx.removed(p, url);
          continue;
        }
        if (!known) {
          values.set(key, { t: entry.title, n: local.length, vt: local }                       );
          continue;
        }
        const knownTimes = keptTimes(Array.isArray(known.vt) ? known.vt.filter((t) => Number.isFinite(t)) : []);
        const oldestKept = knownTimes.length >= MAX_VISIT_TIMES ? knownTimes.reduce((m, t) => Math.min(m, t), Infinity) : -Infinity;
        const missing = local.filter((t) => t >= oldestKept && !near(knownTimes, t));
        if (!missing.length) continue;
        const vt = unionTimes(knownTimes, local);
        values.set(key, {
          t: entry.title || (typeof known.t === "string" ? known.t : ""),
          n: Math.max(typeof known.n === "number" ? known.n : 0, local.length, vt.length),
          vt,
        }                       );
      }
      return { values, ignore: (k) => !values.has(k) };
    },
    editedAt: (v) => lastVisitOf(v                ),
    apply: (visible, changed, base, records) => {
      for (const key of changed) {
        const url = key.slice(2);
        const value = visible.get(key)                            ;
        if (value) {
          const mine = ctx.visited[url];
          const times = keptTimes(Array.isArray(value.vt) ? value.vt : []);
          const oldestKept = times.length >= MAX_VISIT_TIMES ? times.reduce((m, t) => Math.min(m, t), Infinity) : -Infinity;
          if (mine !== undefined && mine >= oldestKept && mine > (ctx.floors[url] ?? -Infinity) && !near(times, mine)) ctx.due(url);
          continue;
        }
        const tombstone = ctx.state.records[key];
        const before = base(key)                            ;
        if (!tombstone && before && lastVisitOf(before) < records.now - HISTORY_WINDOW_MS) continue;
        const deletedAt = Math.min(tombstone ? hlcWall(tombstone.h) : records.now, records.now);
        if (deletedAt > (ctx.floors[url] ?? -Infinity)) ctx.floors[url] = deletedAt;
        for (const p of ctx.profiles) ctx.removed(p, url);
      }
      return true;
    },
  };
}

                    
                
                             
                    
                                                   
  

function sendsAdapter(ctx             )          {
  return {
    prefix: "send:",
    extract: (_base, queued, now, _known, remote) => {
      const values = new Map                 ();
      const tombstones = new Set        ();
      const gone = new Set        ();
      for (const s of ctx.sends()) {
        if (s.scope !== ctx.scope) continue;
        const record = remote(s.key);
        if (record === null) gone.add(s.key);
        else if (now >= s.value.at + SEND_LIFETIME_MS) {
          if (record === undefined) gone.add(s.key);
          else if (!queued(s.key)) tombstones.add(s.key);
        } else values.set(s.key, s.value);
      }
      for (const a of ctx.acks()) {
        if (a.scope !== ctx.scope) continue;
        const record = remote(a.key);
        if (record === null || record === undefined) gone.add(a.key);
        else tombstones.add(a.key);
      }
      if (gone.size) ctx.drop(ctx.scope, gone);
      return {
        values,
        ignore: (k) => !tombstones.has(k),
        published: (keys) => ctx.drop(ctx.scope, new Set([...keys].filter((k) => tombstones.has(k)))),
      };
    },
    apply: () => true,
  };
}

                     
                
                              
                                                   
  

const sameLogin = (record         , value            ) => {
  const r = record                                          ;
  return !!r && typeof r === "object" && r.o === value.o && r.u === value.u && r.s === value.s;
};

function loginsAdapter(ctx              )          {
  return {
    prefix: "pws:",
    publishAfterPull: true,
    extract: (_base, _queued, _now, _known, remote, stamp) => {
      const values = new Map                 ();
      const settled = new Set        ();
      for (const l of ctx.saves()) {
        if (l.scope !== ctx.scope) continue;
        if (sameLogin(remote(l.key), l.value) || (stamp(l.key) ?? null) !== l.seen) settled.add(l.key);
        else values.set(l.key, l.value);
      }
      if (settled.size) ctx.drop(ctx.scope, settled);
      return {
        values,
        ignore: (k) => !values.has(k),
        published: (keys) => ctx.drop(ctx.scope, new Set(keys)),
      };
    },
    apply: () => true,
  };
}

                        
                
                    
                          
                                                   
  

const sameValue = (a         , b         ) => JSON.stringify(a) === JSON.stringify(b);

function bookmarksAdapter(ctx                 )          {
  return {
    prefix: "bm:",
    extract: (base, _queued, _now, _known, remote) => {
      const ops = ctx.ops().filter((o) => o.scope === ctx.scope);
      if (!ops.length) return { values: new Map(), ignore: () => true };
      const view = visible(ctx.state, "bm:");
      const values = new Map                 ();
      const deletes = new Set        ();
      const settled = new Set        ();
      const children = new Map                  ();
      for (const [k, v] of view) {
        const parent = (v                 ).p;
        if (typeof parent !== "string") continue;
        const list = children.get(parent);
        if (list) list.push(k.slice(3));
        else children.set(parent, [k.slice(3)]);
      }
      const otherPositions = [...view]
        .filter(([, v]) => (v                 ).p === "other" && typeof (v                 ).pos === "string")
        .map(([k, v]) => [(v                 ).pos, k]         )
        .sort((a, z) => (a[0] < z[0] ? -1 : a[0] > z[0] ? 1 : a[1] < z[1] ? -1 : 1))
        .map(([pos]) => pos                      );
      for (const o of ops) {
        const key = `bm:${o.key}`;
        if (o.op === "add") {
          if (o.value.pos === undefined) {
            o.value.pos = assignPositions([...otherPositions, undefined]).at(-1) ;
            otherPositions.push(o.value.pos);
          }
          const record = remote(key);
          if (record !== undefined && (record === null || sameValue(record, o.value))) {
            settled.add(o.key);
            continue;
          }
          values.set(key, o.value);
        } else {
          if (remote(key) === null || remote(key) === undefined || base(key) === undefined) {
            settled.add(o.key);
            continue;
          }
          const stack = [o.key];
          while (stack.length) {
            const at = stack.pop() ;
            if (deletes.has(`bm:${at}`)) continue;
            deletes.add(`bm:${at}`);
            for (const child of children.get(at) ?? []) stack.push(child);
          }
        }
      }
      for (const k of deletes) values.delete(k);
      if (settled.size) ctx.drop(ctx.scope, settled);
      return {
        values,
        ignore: (k) => !values.has(k) && !deletes.has(k),
        published: (keys) => ctx.drop(ctx.scope, new Set([...keys].map((k) => k.slice(3)))),
      };
    },
    apply: () => true,
  };
}

});
__define("packages/sync/src/companion/legacy.ts", function (exports, __require) {
  __export(exports, "fromLegacyUrl", () => fromLegacyUrl);
  __export(exports, "fromLegacy", () => fromLegacy);
const LEGACY_URLS                     = [
  ["netnyahoo://yahu", "ardia://game"],
  ["chrome://yahu", "chrome://game"],
  ["netnyahoo://", "ardia://"],
];

function fromLegacyUrl(url        )         {
  const lower = url.toLowerCase();
  for (const prefix of ["", "view-source:"]) {
    for (const [old, now] of LEGACY_URLS) {
      if (!lower.startsWith(prefix + old)) continue;
      const rest = url.slice(prefix.length + old.length);
      if (!old.endsWith("://") && rest && !"/?#".includes(rest[0] )) continue;
      return url.slice(0, prefix.length) + now + rest;
    }
  }
  return url;
}

function fromLegacy   (value   )    {
  if (typeof value === "string") return fromLegacyUrl(value)     ;
  if (Array.isArray(value)) return value.map(fromLegacy)     ;
  if (value && typeof value === "object") {
    const out                          = {};
    for (const [key, v] of Object.entries(value                           )) out[key] = fromLegacy(v);
    return out     ;
  }
  return value;
}

});
__define("packages/sync/src/companion/saves.ts", function (exports, __require) {
  __export(exports, "queuedLogins", () => queuedLogins);
  __export(exports, "pruneQueuedLogins", () => pruneQueuedLogins);
  __export(exports, "companionSaveLogin", () => companionSaveLogin);
                                                   
const { loginsAdapter } = __require("packages/sync/src/companion/adapters.ts");
const { escapedBytes, fillableOrigin, isSeal, LOGIN_SAVE_LIFETIME_MS, LONGEST_USERNAME, MOST_PENDING_LOGINS } = __require("packages/sync/src/companion/logins.ts");
const { loaded, save } = __require("packages/sync/src/companion/state.ts");
const { dataOwner, liveProfiles } = __require("packages/sync/src/companion/view.ts");

const ownerScope = (syncId        ) => `p:${syncId}`;
const refused = { saved: false, refused: true }         ;

const queuedLogins = (c                , scope        ) =>
  loginsAdapter({
    scope,
    saves: () => c.logins ?? [],
    drop: (s, keys) => {
      c.logins = (c.logins ?? []).filter((l) => l.scope !== s || !keys.has(l.key));
    },
  });

function pruneQueuedLogins(c                , app            , now        ) {
  const profiles = liveProfiles(app);
  c.logins = (c.logins ?? []).filter(
    (l) => now - l.at < LOGIN_SAVE_LIFETIME_MS && typeof l.profile === "string" && profiles.has(l.profile) && ownerScope(dataOwner(app, l.profile)) === l.scope,
  );
}

function companionSaveLogin(input                                                                                                   ) {
  const c = loaded();
  const app = c.scopes.app;
  if (!liveProfiles(app).has(input.profile)) return refused;
  const { owner, origin, username, sealed } = input;
  if (typeof owner !== "string" || typeof origin !== "string" || typeof username !== "string" || typeof sealed !== "string") return refused;
  if (!fillableOrigin(origin) || escapedBytes(username) > LONGEST_USERNAME || !isSeal(sealed)) return refused;
  const scope = ownerScope(dataOwner(app, input.profile));
  if (scope !== ownerScope(owner)) return refused;
  const key = `pws:${origin}\n${username}`;
  const others = (c.logins ?? []).filter((l) => l.scope !== scope || l.key !== key);
  if (others.length >= MOST_PENDING_LOGINS) return refused;
  const previous = c.logins;
  const at = typeof input.at === "number" && Number.isFinite(input.at) ? input.at : Date.now();
  const seen = c.scopes[scope]?.records[key]?.h ?? null;
  c.logins = [...others, { profile: input.profile, scope, key, value: { o: origin, u: username, s: sealed }, seen, at }];
  let saved = false;
  try {
    saved = save(true);
  } finally {
    if (!saved) c.logins = previous;
  }
  return { saved };
}

});
__define("packages/sync/src/companion/logins.ts", function (exports, __require) {
  __export(exports, "LONGEST_SEALED", () => LONGEST_SEALED);
  __export(exports, "LONGEST_USERNAME", () => LONGEST_USERNAME);
  __export(exports, "LONGEST_PROFILE_ESCAPED_BYTES", () => LONGEST_PROFILE_ESCAPED_BYTES);
  __export(exports, "LONGEST_OWNER_ESCAPED_BYTES", () => LONGEST_OWNER_ESCAPED_BYTES);
  __export(exports, "MOST_LOGINS", () => MOST_LOGINS);
  __export(exports, "MOST_LOGIN_BYTES", () => MOST_LOGIN_BYTES);
  __export(exports, "ROW_OVERHEAD", () => ROW_OVERHEAD);
  __export(exports, "INDEX_HEADER_BYTES", () => INDEX_HEADER_BYTES);
  __export(exports, "MOST_INDEX_BYTES", () => MOST_INDEX_BYTES);
  __export(exports, "escapedBytes", () => escapedBytes);
  __export(exports, "isSeal", () => isSeal);
  __export(exports, "fillableOrigin", () => fillableOrigin);
  __export(exports, "MOST_PENDING_LOGINS", () => MOST_PENDING_LOGINS);
  __export(exports, "LOGIN_SAVE_LIFETIME_MS", () => LOGIN_SAVE_LIFETIME_MS);
  __export(exports, "viewLogins", () => viewLogins);
const { visible } = __require("packages/sync/src/scope.ts");
                                                   

                                                                             
                                                                    
                                                                          

const LONGEST_SEALED = 8192;
const LONGEST_USERNAME = 512;
const LONGEST_PROFILE_ESCAPED_BYTES = 384;
const LONGEST_OWNER_ESCAPED_BYTES = 128;
const MOST_LOGINS = 5000;
const MOST_LOGIN_BYTES = 4 * 1024 * 1024;
const ROW_OVERHEAD = 640;
const INDEX_HEADER_BYTES = 1024;
const MOST_INDEX_BYTES = MOST_LOGIN_BYTES + MOST_LOGINS * ROW_OVERHEAD + INDEX_HEADER_BYTES;

const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;

function escapedBytes(text        )         {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit === 0x22 || unit === 0x5c || unit === 0x2f) bytes += 2;
    else if (unit < 0x20 || unit === 0x2028 || unit === 0x2029) bytes += 6;
    else if (unit < 0x80) bytes += 1;
    else if (unit < 0x800) bytes += 2;
    else if (unit >= 0xd800 && unit <= 0xdbff && i + 1 < text.length && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      bytes += 4;
      i += 1;
    } else if (unit >= 0xd800 && unit <= 0xdfff) bytes += 6;
    else bytes += 3;
  }
  return bytes;
}

const isSeal = (s        ) => s.length >= 4 && s.length <= LONGEST_SEALED && s.length % 4 === 0 && BASE64.test(s);

const HOST_LABEL = /^[a-z0-9_](?:[a-z0-9_-]{0,61}[a-z0-9_])?$/;
const DOTTED_QUAD = /^(?:0|[1-9]\d{0,2})(?:\.(?:0|[1-9]\d{0,2})){3}$/;
const HTTPS_ORIGIN = /^https:\/\/([^/:@\s]{1,253})(?::([1-9]\d{0,4}))?$/;

function fillableOrigin(origin        )          {
  const match = HTTPS_ORIGIN.exec(origin);
  if (!match) return false;
  const [, host, port] = match                                                   ;
  if (port !== undefined && (Number(port) > 65535 || port === "443")) return false;
  const labels = (host.endsWith(".") ? host.slice(0, -1) : host).split(".");
  if (!labels.every((label) => HOST_LABEL.test(label))) return false;
  if (/^\d+$/.test(labels[labels.length - 1] ) || /^0x[0-9a-f]*$/.test(labels[labels.length - 1] )) return DOTTED_QUAD.test(host) && labels.every((label) => Number(label) <= 255);
  return true;
}

const byKey = (a           , z           ) => (a.origin < z.origin ? -1 : a.origin > z.origin ? 1 : a.username < z.username ? -1 : a.username > z.username ? 1 : 0);

function ownerLogins(scope                        )              {
  const sealed              = [];
  for (const [k, v] of scope ? visible(scope, "pws:") : []) {
    const { o, u, s } = (v && typeof v === "object" ? v : {})                                             ;
    if (typeof o !== "string" || typeof u !== "string" || typeof s !== "string" || !isSeal(s)) continue;
    if (k !== `pws:${o}\n${u}` || !fillableOrigin(o) || escapedBytes(u) > LONGEST_USERNAME) continue;
    sealed.push({ origin: o, username: u, sealed: s });
  }
  return sealed.sort(byKey);
}

const MOST_PENDING_LOGINS = 64;
const LOGIN_SAVE_LIFETIME_MS = 10 * 60_000;

function viewLogins(owners          , scopes                            )             {
  let count = 0;
  let bytes = 0;
  let truncated = false;
  const listed = [...new Set(owners)].sort().map((owner) => {
    const logins              = [];
    if (escapedBytes(owner) > LONGEST_OWNER_ESCAPED_BYTES) return { owner, logins };
    for (const login of ownerLogins(scopes[`p:${owner}`])) {
      const charge = escapedBytes(login.origin) + escapedBytes(login.username) + escapedBytes(login.sealed);
      if (count >= MOST_LOGINS || bytes + charge > MOST_LOGIN_BYTES) {
        truncated = true;
        continue;
      }
      count += 1;
      bytes += charge;
      logins.push(login);
    }
    return { owner, logins };
  });
  return { owners: listed, truncated };
}

});
__define("packages/sync/src/companion/view.ts", function (exports, __require) {
  __export(exports, "MAX_HISTORY_ITEMS", () => MAX_HISTORY_ITEMS);
  __export(exports, "liveProfiles", () => liveProfiles);
  __export(exports, "defaultProfileId", () => defaultProfileId);
  __export(exports, "dataOwner", () => dataOwner);
  __export(exports, "pinnedArea", () => pinnedArea);
  __export(exports, "bookmarkTree", () => bookmarkTree);
  __export(exports, "historyList", () => historyList);
  __export(exports, "buildView", () => buildView);
const { visible } = __require("packages/sync/src/scope.ts");
const { has, own: ownOf } = __require("packages/sync/src/scopeState.ts");
const { fromLegacy } = __require("packages/sync/src/companion/legacy.ts");
const { folderChildren } = __require("packages/sync/src/folders.ts");
const { lastVisitOf } = __require("packages/sync/src/companion/adapters.ts");
const { viewLogins } = __require("packages/sync/src/companion/logins.ts");
const { themeOf } = __require("packages/sync/src/companion/theme.ts");

                                            

const MAX_HISTORY_ITEMS = 2_000;
const MAX_BOOKMARK_DEPTH = 100;

                            
                                                                                          

                                                                                                                                 
                                                                                                                                            
                                                                                      
                                                                         
                                                                             
                                                                                                                            
                                                                                                                                                            
                                                                                     
                    
                 
               
                       
                      
                     
                          
                        
                               
                                                                     
                            
                         
                      
  
                                                                                                                                              
                                                                                                             
                                                                                                                                                                            

const str = (v         , fallback = "") => (typeof v === "string" ? v : fallback);
const optStr = (v         ) => (typeof v === "string" && v ? v : null);
const kindOf = (v         )       => (v === "phone" ? "phone" : "mac");
const byPosThenKey =                                         (a   , z   ) => (a.pos < z.pos ? -1 : a.pos > z.pos ? 1 : a.key < z.key ? -1 : a.key > z.key ? 1 : 0);

function liveProfiles(app                        )                             {
  const out = new Map                       ();
  if (!app) return out;
  for (const [k, v] of visible(app, "prof:")) if (v && typeof v === "object") out.set(k.slice(5), v                 );
  return out;
}

function defaultProfileId(profiles                            )                {
  const ids = [...profiles.keys()].sort();
  return ids.find((id) => profiles.get(id) .d === true) ?? ids[0] ?? null;
}

function dataOwner(app                        , syncId        )         {
  if (!app) return syncId;
  const profiles = liveProfiles(app);
  const path = [syncId];
  for (let at = syncId; ; ) {
    const owner = (app.records[`share:${at}`]?.v                                      )?.o;
    if (typeof owner !== "string" || owner === at || !profiles.has(owner)) return at;
    const loop = path.indexOf(owner);
    if (loop >= 0) return path.slice(loop).sort()[0] ;
    path.push(owner);
    at = owner;
  }
}

function deviceTabs(scope                        , me        , devices                         )                   {
  if (!scope) return [];
  const out                   = [];
  for (const [k, v] of visible(scope, "tabs:")) {
    const deviceId = k.slice(5);
    const device = devices.get(deviceId);
    const value = v              ;
    if (deviceId === me || !device || !Array.isArray(value?.tabs)) continue;
    const seen = new Set        ();
    const tabs                                   = [];
    for (const t of value.tabs) {
      const url = fromLegacy(str(t?.u));
      const title = str(t?.t);
      if (!url || seen.has(`${url}\n${title}`)) continue;
      seen.add(`${url}\n${title}`);
      tabs.push({ url, title });
    }
    if (!tabs.length) continue;
    out.push({ deviceId, deviceName: device.name || str(value.n) || "Unknown Device", kind: value.k ? kindOf(value.k) : device.kind, tabs, lastSeen: device.lastSeen });
  }
  return out.sort((a, z) => (devices.get(z.deviceId) .lastSeen ?? 0) - (devices.get(a.deviceId) .lastSeen ?? 0) || (a.deviceId < z.deviceId ? -1 : 1));
}

function sendTargets(scope                        , me        , devices                         )           {
  if (!scope) return [];
  return [...devices.values()]
    .filter((d) => d.id !== me && d.canReceiveTabs && has(scope.seen, d.id))
    .sort((a, z) => ownOf(scope.seen, z.id)  - ownOf(scope.seen, a.id)  || (a.id < z.id ? -1 : 1))
    .map((d) => d.id);
}

                                                                                                    
                                                                                       

function pinnedArea(scope                        )                        {
  if (!scope) return { tiles: [], sections: [] };
  const records = (prefix        ) => visible(scope, prefix);
  const pins = new Map                  ();
  for (const [k, v] of records("pin:t:")) if (v && typeof v === "object") pins.set(k.slice(6), fromLegacy(v            ));
  const groupValues = new Map                   ();
  for (const [k, v] of records("pin:g:")) if (v && typeof v === "object") groupValues.set(k.slice(6), v             );
  const nestValues = new Map                   ();
  for (const [k, v] of records("pinn:g:")) if (v && typeof v === "object") nestValues.set(k.slice(7), v             );
  const rows = new Set([...records("pinrow:")].filter(([, v]) => v === 1).map(([k]) => k.slice(7)));
  const order = records("pord:g:");
  const all = new Set([...groupValues.keys(), ...nestValues.keys()]);
  const parent = new Map                       ();
  for (const id of all) {
    const p = nestValues.get(id)?.p;
    parent.set(id, typeof p === "string" && p !== id && all.has(p) ? p : null);
  }
  for (const start of [...all].sort()) {
    const path           = [];
    for (let at                = start; at; at = parent.get(at) ?? null) {
      const loop = path.indexOf(at);
      if (loop >= 0) {
        parent.set(path.slice(loop).sort()[0] , null);
        break;
      }
      path.push(at);
    }
  }
  const chainUp = (id        ) => {
    const out           = [];
    for (let g                = id; g && !out.includes(g); g = parent.get(g) ?? null) out.push(g);
    return out;
  };
  const groupOf = new Map                       ();
  for (const [key, v] of pins) groupOf.set(key, typeof v.g === "string" && all.has(v.g) ? v.g : null);
  for (const [k, v] of records("pinn:t:")) {
    const key = k.slice(7);
    const inner = (v                   )?.g;
    const g = groupOf.get(key);
    if (!g || typeof inner !== "string" || !all.has(inner)) continue;
    if (chainUp(inner).at(-1) === chainUp(g).at(-1)) groupOf.set(key, inner);
  }
  const tabOf = (key        )                => {
    const v = pins.get(key) ;
    return { key, title: optStr(v.t) ?? str(v.ti), url: str(v.u), icon: optStr(v.i) };
  };
  const pos = (v                               , key        ) => (typeof v?.pos === "string" ? v.pos : `￿${key}`);
  const standalone = [...pins.keys()].filter((k) => groupOf.get(k) === null).map((key) => ({ key, pos: pos(pins.get(key), key) }));
  const roots = [...all].filter((id) => !parent.get(id)).map((key) => ({ key, pos: pos(groupValues.get(key), key) }));
  const areaSlots = [...standalone.map((s) => ({ ...s, group: false })), ...roots.map((r) => ({ ...r, group: true }))].sort(byPosThenKey);

  const kids = new Map                                                                          ();
  const placed = new Set        ();
  const members = [...pins.keys()]
    .filter((k) => groupOf.get(k))
    .map((key) => ({ key, pos: pos(pins.get(key), key), chain: chainUp(groupOf.get(key) ).reverse() }))
    .sort(byPosThenKey);
  for (const m of members) {
    m.chain.forEach((g, i) => {
      if (i === 0 || placed.has(g)) return;
      placed.add(g);
      kids.set(m.chain[i - 1] , [...(kids.get(m.chain[i - 1] ) ?? []), { group: true, key: g }]);
    });
    const leaf = m.chain.at(-1) ;
    kids.set(leaf, [...(kids.get(leaf) ?? []), { group: false, key: m.key }]);
  }
  const lookOf = (id        )            => (parent.get(id) ? (nestValues.get(id) ?? groupValues.get(id)) : (groupValues.get(id) ?? nestValues.get(id))) ?? {};
  const groupView = (id        )                  => {
    const look = lookOf(id);
    return {
      key: id,
      name: str(look.n),
      icon: optStr(look.i),
      color: optStr(look.c),
      items: (kids.get(id) ?? []).map((x) => (x.group ? { group: groupView(x.key) } : { tab: tabOf(x.key) })),
    };
  };

  const folderOf = new Map                ();
  for (const [k, v] of records("tilefold:")) {
    if (k.startsWith("tilefold:n:")) continue;
    const f = (v                   )?.f;
    if (typeof f === "string" && f) folderOf.set(k.slice(9), f);
  }
  const folderName = (id        ) => str((scope.records[`tilefold:n:${id}`]?.v                                      )?.n);
  const tileKeys = areaSlots.filter((s) => !s.group && !rows.has(s.key)).map((s) => s.key);
  const folderMembers = new Map                  ();
  for (const key of tileKeys) {
    const f = folderOf.get(key);
    if (f) folderMembers.set(f, [...(folderMembers.get(f) ?? []), key]);
  }
  const tiles                   = [];
  const emitted = new Set        ();
  for (const key of tileKeys) {
    const f = folderOf.get(key);
    const inFolder = f ? folderMembers.get(f)  : [];
    if (!f || inFolder.length < 2) {
      tiles.push({ ...tabOf(key), folder: null });
      continue;
    }
    if (emitted.has(f)) continue;
    emitted.add(f);
    const tabs = inFolder.map(tabOf);
    tiles.push({ key: `tilefold:${f}`, title: folderName(f) || "Folder", url: tabs[0] .url, icon: null, folder: tabs });
  }

  const blocks = areaSlots.filter((s) => (s.group ? !!kids.get(s.key)?.length : rows.has(s.key)));
  const rowKeys = new Set(blocks.filter((b) => !b.group).map((b) => b.key));
  const anchorOf = (group        ) => {
    const v = order.get(`pord:g:${group}`)                               ;
    if (v === undefined) return undefined;
    return typeof v?.a === "string" ? v.a : null;
  };
  let ordered = blocks;
  if (blocks.some((b) => b.group && anchorOf(b.key) !== undefined)) {
    const placedAfter = new Map                              ();
    const last                = [];
    for (const g of blocks.filter((b) => b.group)) {
      const a = anchorOf(g.key);
      if (a === null || (a !== undefined && rowKeys.has(a))) placedAfter.set(a, [...(placedAfter.get(a) ?? []), g]);
      else last.push(g);
    }
    ordered = [...(placedAfter.get(null) ?? []), ...blocks.filter((b) => !b.group).flatMap((r) => [r, ...(placedAfter.get(r.key) ?? [])]), ...last];
  }
  const sections = ordered.map((b)                    => (b.group ? { group: groupView(b.key) } : { tab: tabOf(b.key) }));
  return { tiles, sections };
}

function bookmarkTree(scope                        )                 {
  if (!scope) return [];
  const values = new Map                       ();
  for (const [k, v] of visible(scope, "bm:")) {
    const b = v                 ;
    if (k !== "bm:bar" && k !== "bm:other" && b && typeof b === "object" && (b.k === "u" || b.k === "f")) values.set(k.slice(3), fromLegacy(b));
  }
  const parentOf = new Map                ();
  for (const [key, v] of values) {
    const p = typeof v.p === "string" ? v.p : "other";
    parentOf.set(key, p === "bar" || p === "other" ? p : values.get(p)?.k === "f" ? p : "other");
  }
  const children = folderChildren(parentOf, [...values.keys()].sort(), "other");
  const sorted = (parent        ) =>
    (children.get(parent) ?? []).map((key) => ({ key, pos: str(values.get(key) .pos) })).sort(byPosThenKey).map((x) => x.key);
  const node = (key        , root                        )               => {
    const v = values.get(key) ;
    const folder = v.k === "f";
    return {
      key,
      title: str(v.t),
      url: folder ? null : str(v.u),
      added: typeof v.a === "number" && Number.isFinite(v.a) ? v.a : 0,
      root,
      children: folder ? [] : null,
    };
  };
  const tree = [...sorted("bar").map((k) => node(k, "bar")), ...sorted("other").map((k) => node(k, "other"))];
  const folders = tree.map((folder) => ({ folder, depth: 1 }));
  while (folders.length) {
    const { folder, depth } = folders.pop() ;
    if (!folder.children || depth >= MAX_BOOKMARK_DEPTH) continue;
    for (const k of sorted(folder.key)) {
      const child = node(k, null);
      folder.children.push(child);
      folders.push({ folder: child, depth: depth + 1 });
    }
  }
  return tree;
}

function historyList(scope                        )                {
  if (!scope) return [];
  const out                = [];
  for (const [k, v] of visible(scope, "h:")) {
    const h = v                ;
    if (!h || typeof h !== "object" || !Array.isArray(h.vt) || !h.vt.length) continue;
    out.push({ url: fromLegacy(k.slice(2)), title: str(h.t), visits: typeof h.n === "number" ? h.n : h.vt.length, lastVisit: lastVisitOf(h) });
  }
  return out.sort((a, z) => z.lastVisit - a.lastVisit || (a.url < z.url ? -1 : 1)).slice(0, MAX_HISTORY_ITEMS);
}

function settingOf(app            , name        )          {
  const record = app.records[`set:${name}`]?.v                                      ;
  return record && typeof record === "object" ? fromLegacy(record.v) : undefined;
}

function oneOf                  (value         , choices              )           {
  return typeof value === "string" && (choices                     ).includes(value) ? (value     ) : null;
}

function lookOf(app            )                  {
  const interfaceStyle = oneOf(settingOf(app, "interfaceStyle"), ["glass", "classic"]         );
  const appearance = oneOf(settingOf(app, "appearance"), ["auto", "light", "dark"]         );
  return interfaceStyle === null && appearance === null ? null : { interfaceStyle, appearance };
}

function searchOf(app            )                    {
  const setting = (name        ) => settingOf(app, name);
  const engine = setting("searchEngine");
  const customUrl = setting("customSearchUrl");
  const custom = setting("customSearchEngines");
  if (engine === undefined && customUrl === undefined && custom === undefined) return null;
  const engines = Array.isArray(custom)
    ? custom
        .filter((e) => e && typeof e === "object" && ["id", "name", "keyword", "url"].every((f) => typeof (e                           )[f] === "string"))
        .map((e) => {
          const { id, name, keyword, url } = e                          ;
          return { id: id , name: name , keyword: keyword , url: url  };
        })
    : [];
  return { engineId: typeof engine === "string" && engine ? engine : "google", customURL: optStr(customUrl), customEngines: engines };
}

function spaceOrder(app            , me        )           {
  let newest                                                        = null;
  for (const [k, v] of visible(app, "dev:")) {
    const id = k.slice(4);
    const stamp = app.records[k]?.h;
    const listed = (v                      )?.o;
    if (id === me || typeof stamp !== "string" || !Array.isArray(listed)) continue;
    const order = [...new Set(listed.filter((profile)                    => typeof profile === "string"))];
    if (!order.length) continue;
    if (!newest || stamp > newest.stamp || (stamp === newest.stamp && id < newest.id)) newest = { stamp, id, order };
  }
  return newest?.order ?? [];
}

function buildView(scopes                            , me        )       {
  const app = scopes.app;
  if (!app) return { devices: [], profiles: [], logins: [], loginsTruncated: false, search: null, look: null };
  const lastSeen = new Map                ();
  for (const scope of Object.values(scopes)) {
    for (const [device, at] of Object.entries(scope.seen)) lastSeen.set(device, Math.max(at, lastSeen.get(device) ?? 0));
  }
  const devices = new Map                    ();
  for (const [k, v] of visible(app, "dev:")) {
    const id = k.slice(4);
    const d = v               ;
    devices.set(id, {
      id,
      name: str(d?.n) || "Unknown Device",
      kind: kindOf(d?.k),
      lastSeen: lastSeen.get(id) ?? null,
      isCurrent: id === me,
      canReceiveTabs: Array.isArray(d?.f) && d.f.includes("send"),
    });
  }
  const deviceList = [...devices.values()].sort((a, z) => Number(z.isCurrent) - Number(a.isCurrent) || (z.lastSeen ?? 0) - (a.lastSeen ?? 0) || (a.id < z.id ? -1 : 1));
  const profiles = liveProfiles(app);
  const defaultId = defaultProfileId(profiles);
  const profileList                = [...profiles].map(([syncId, p]) => {
    const own = scopes[`p:${syncId}`];
    const data = scopes[`p:${dataOwner(app, syncId)}`];
    return {
      syncId,
      name: str(p.n) || "Profile",
      color: optStr(p.c),
      icon: optStr(p.i),
      isDefault: syncId === defaultId,
      theme: themeOf(app, syncId, p.th),
      sendTargets: sendTargets(own, me, devices),
      deviceTabs: deviceTabs(own, me, devices),
      pinned: pinnedArea(own),
      bookmarks: bookmarkTree(data),
      history: historyList(data),
      loginsOwner: dataOwner(app, syncId),
    };
  });
  const rank = new Map(spaceOrder(app, me).map((id, i) => [id, i]));
  const placed = (p             ) => rank.get(p.syncId) ?? rank.size;
  profileList.sort((a, z) => placed(a) - placed(z) || Number(z.isDefault) - Number(a.isDefault) || a.name.localeCompare(z.name) || (a.syncId < z.syncId ? -1 : 1));
  const logins = viewLogins(profileList.map((p) => p.loginsOwner), scopes);
  return { devices: deviceList, profiles: profileList, logins: logins.owners, loginsTruncated: logins.truncated, search: searchOf(app), look: lookOf(app) };
}

});
__define("packages/sync/src/folders.ts", function (exports, __require) {
  __export(exports, "folderChildren", () => folderChildren);
function reachesRoot(parentOf                     , rooted             , from        )          {
  const seen = new Set        ();
  for (let at = from; parentOf.has(at); at = parentOf.get(at) ) {
    if (rooted.has(at)) return true;
    if (seen.has(at)) return false;
    seen.add(at);
  }
  return true;
}

function folderChildren(parentOf                     , keys          , fallback        )                        {
  const rooted = new Set        ();
  for (const key of keys) {
    const path = [key];
    const seen = new Set([key]);
    let looped = false;
    for (let at = parentOf.get(key) ; parentOf.has(at) && !rooted.has(at); at = parentOf.get(at) ) {
      if (seen.has(at)) {
        parentOf.set(key, fallback);
        if (!reachesRoot(parentOf, rooted, fallback)) parentOf.delete(fallback);
        looped = true;
        break;
      }
      seen.add(at);
      path.push(at);
    }
    if (looped) rooted.add(key);
    else for (const at of path) rooted.add(at);
  }
  const children = new Map                  ();
  for (const key of parentOf.keys()) {
    const list = children.get(parentOf.get(key) );
    if (list) list.push(key);
    else children.set(parentOf.get(key) , [key]);
  }
  return children;
}

});
__define("packages/sync/src/companion/theme.ts", function (exports, __require) {
  __export(exports, "themeOf", () => themeOf);
                                                   

                                                                                                     
                                                             
                                                                                                                                                  
                                                                                                                                                            

function hex(n         ) {
  const v = typeof n === "number" && Number.isFinite(n) ? Math.min(1, Math.max(0, n)) : 0;
  return Math.round(v * 255).toString(16).padStart(2, "0").toUpperCase();
}

function colorsOf(look         )                  {
  if (!look || typeof look !== "object" || !Array.isArray((look                       ).stops)) return null;
  const out           = [];
  for (const stop of (look                        ).stops.slice(0, 16)) {
    if (out.length >= 3) break;
    const c = (stop                                              )?.color;
    if (!c || ![c.r, c.g, c.b].every((n) => typeof n === "number" && Number.isFinite(n) && Math.abs(n) < 4)) continue;
    const alpha = typeof c.a === "number" && Number.isFinite(c.a) ? Math.min(1, Math.max(0, c.a)) : 1;
    out.push(`#${hex(c.r)}${hex(c.g)}${hex(c.b)}${alpha < 1 ? hex(alpha) : ""}`);
  }
  return out.length ? out : null;
}

const TEXTURES                              = ["grain", "sand", "denim", "tweed"];
const DEFAULT_ANGLE = 135;
const unit = (v         , fallback        ) => (typeof v === "number" && Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : fallback);
const degrees = (v         ) => (typeof v === "number" && Number.isFinite(v) ? ((v % 360) + 360) % 360 : null);

function themeLookOf(look         , angle         )                       {
  if (!look || typeof look !== "object" || !Array.isArray((look                       ).stops)) return null;
  const t = look                           ;
  const stops                  = [];
  for (const raw of (t.stops             ).slice(0, 16)) {
    if (stops.length >= 3) break;
    const s = raw                                  ;
    const c = s?.color                                       ;
    if (!c || ![c.r, c.g, c.b].every((n) => typeof n === "number" && Number.isFinite(n) && Math.abs(n) < 4)) continue;
    stops.push({ color: { r: c.r          , g: c.g          , b: c.b          , a: unit(c.a, 1) }, x: unit(s .x, 0.5), y: unit(s .y, 0.5) });
  }
  if (!stops.length) return null;
  return {
    stops,
    intensity: unit(t.intensity, 0.6),
    grain: unit(t.grain, 0),
    texture: TEXTURES.includes(t.texture                    ) ? (t.texture                    ) : "grain",
    translucency: unit(t.translucency, 1),
    angle: degrees(angle) ?? degrees(t.angle) ?? DEFAULT_ANGLE,
  };
}

function themeOf(app            , syncId        , profileTheme         )                   {
  const record = app.records[`pth:${syncId}`]?.v                                              ;
  const theme = record ? (record.preset === true ? null : record.t) : profileTheme;
  const colors = colorsOf(theme);
  if (!colors) return null;
  const angles = (record ? app.records[`pth:${syncId}:angle`]?.v : null)                                              ;
  const t = theme                           ;
  const look = themeLookOf(theme, angles?.a);
  if (!look) return null;
  const lightAngle = degrees(angles?.a) ?? degrees(t.angle);
  const dark = themeLookOf(t.dark, angles?.d ?? (t.dark                                       )?.angle ?? lightAngle);
  const mode = t.mode === "light" || t.mode === "dark" ? t.mode : "auto";
  return { colors, darkColors: colorsOf(t.dark), mode, look, dark };
}

});
__define("packages/sync/src/companion/sendState.ts", function (exports, __require) {
  __export(exports, "forgetOldSends", () => forgetOldSends);
  __export(exports, "noteRecoveredSends", () => noteRecoveredSends);
  __export(exports, "companionSendPublished", () => companionSendPublished);
const { pullSettled } = __require("packages/sync/src/fileHealth.ts");
                                                            
const { loaded } = __require("packages/sync/src/companion/state.ts");
const { liveProfiles } = __require("packages/sync/src/companion/view.ts");
const { DAY_MS, SEND_LIFETIME_MS } = __require("packages/sync/src/companion/adapters.ts");

const APP = "app";
const SEND_KEY_KEPT_MS = SEND_LIFETIME_MS + DAY_MS;

function forgetOldSends(c                , now        ) {
  const sent = (c.sent ??= {});
  for (const [key, at] of Object.entries(sent)) if (now - at > SEND_KEY_KEPT_MS) delete sent[key];
  const published = c.publishedSends;
  if (published) for (const [key, at] of Object.entries(published)) if (now - at > SEND_KEY_KEPT_MS) delete published[key];
  return sent;
}

function noteRecoveredSends(c                , file         , now        ) {
  for (const op of file.ops) {
    if (op.k.startsWith("send:") && op.v !== null) (c.publishedSends ??= {})[op.k] = now;
  }
}

                                                                                                              

function recordPublication(state                        , key        )                                              {
  if (!state) return;
  if (state.journal?.some((file) => file.ops.some((op) => op.k === key))) return "pendingRecovery";
  const record = state.records[key];
  if (!record || state.outbox.some((op) => op.k === key) || state.skippedOversized?.[key] === record.h) return;
  return "published";
}

function companionSendPublished(input                                   )                                           {
  const c = loaded();
  const key = `send:${input.key}`;
  if (c.publishedSends?.[key] !== undefined) return { published: true, state: "published" };
  const queued = c.sends.find((s) => s.key === key);
  if (queued) {
    const state = c.scopes[queued.scope];
    const publication = recordPublication(state, key);
    if (publication) return { published: publication === "published", state: publication };
    const record = state?.records[key];
    if (record && state?.skippedOversized?.[key] === record.h) {
      return { published: false, state: "oversized" };
    }
    const profileId = queued.scope.startsWith("p:") ? queued.scope.slice(2) : null;
    const appScope = c.scopes[APP];
    if (profileId && c.pulled[APP] && appScope && pullSettled(appScope) && !liveProfiles(appScope).has(profileId)) {
      return { published: false, state: "missingSpace" };
    }
    return { published: false, state: "queued" };
  }
  const scopes = Object.values(c.scopes);
  const publications = scopes.map((state) => recordPublication(state, key));
  if (publications.includes("published")) return { published: true, state: "published" };
  if (publications.includes("pendingRecovery")) return { published: false, state: "pendingRecovery" };
  if (scopes.some((state) => state.records[key])) return { published: false, state: "queued" };
  const app = c.scopes[APP];
  if (!c.pulled[APP] || !app?.joined || !pullSettled(app)) return { published: false, state: "pendingRecovery" };
  const profiles = liveProfiles(app);
  const destination = input.profile;
  for (const profile of destination && profiles.has(destination) ? [destination] : profiles.keys()) {
    const scope = `p:${profile}`;
    const state = c.scopes[scope];
    if (!c.pulled[scope] || !state?.joined || !pullSettled(state)) return { published: false, state: "pendingRecovery" };
  }
  return { published: false, state: "missing" };
}

});
globalThis.ArdiaSync = __require("packages/sync/src/companion/index.ts");
})();
