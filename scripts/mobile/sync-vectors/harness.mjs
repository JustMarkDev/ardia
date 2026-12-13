import { canonical } from "../../../packages/sync/src/canon.ts";
import { Clock } from "../../../packages/sync/src/hlc.ts";
import { syncScope } from "../../../packages/sync/src/scope.ts";
import { emptyScope } from "../../../packages/sync/src/scopeState.ts";
import * as cycle from "../../../packages/sync/src/companion/cycle.ts";
import { companionSendPublished } from "../../../packages/sync/src/companion/sendState.ts";
import { companionSaveLogin } from "../../../packages/sync/src/companion/saves.ts";
import { companionChangeFolder, companionForgetView, companionLoad, loaded } from "../../../packages/sync/src/companion/state.ts";

export const DAY = 86_400_000;
export const START = Date.UTC(2026, 9, 1);
export const PHONE = "phoneaaaaaaaaaaaaaaaaaaaaa";
export const MAC = "macaaaaaaaaaaaaaaaaaaaaaaa";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";

export function fileId(counter) {
  let digits = "";
  for (let n = counter; n > 0; n = Math.floor(n / 26)) digits = LETTERS[n % 26] + digits;
  return `f${digits.padStart(25, "a")}`;
}

export class Folder {
  scopes = new Map();
  counter = 0;
  now = START;
  chain = true;
  scope(name) {
    let s = this.scopes.get(name);
    if (!s) this.scopes.set(name, (s = new Map()));
    return s;
  }
  listing(scope, known) {
    const listing = { files: [], pending: [], damaged: [], present: [] };
    for (const [id, e] of [...this.scope(scope)].sort(([a], [z]) => (a < z ? -1 : 1))) {
      listing.present.push(id);
      if (known.includes(id)) continue;
      if (e.partial) listing.damaged.push({ id, age: 0 });
      else listing.files.push({ id, payload: e.payload });
    }
    return listing;
  }
  add(scope, payload, partial = false) {
    const id = fileId(++this.counter);
    this.scope(scope).set(id, { payload, partial });
    return id;
  }
  transport() {
    return {
      write: async (scope, payload) => this.add(scope, payload),
      read: async (scope, known) => this.listing(scope, known),
      remove: async (scope, ids) => {
        for (const id of ids) this.scope(scope).delete(id);
      },
    };
  }
  entries() {
    const out = new Map();
    for (const [scope, files] of this.scopes) for (const [id, e] of files) out.set(`${scope}\n${id}`, { scope, id, payload: e.payload, partial: e.partial });
    return out;
  }
}

export class Mac {
  scopes = {};
  store = {};
  constructor(folder, id = MAC) {
    this.folder = folder;
    this.id = id;
    this.clock = new Clock(id, null, () => folder.now);
  }
  put(scope, key, value) {
    (this.store[scope] ??= new Map()).set(key, value);
  }
  remove(scope, key) {
    this.store[scope]?.delete(key);
  }
  adapters(scope) {
    const store = (this.store[scope] ??= new Map());
    return [
      {
        prefix: "",
        extract: () => ({ values: new Map(store) }),
        apply: (view, changed) => {
          for (const key of changed) {
            if (view.has(key)) store.set(key, view.get(key));
            else store.delete(key);
          }
        },
      },
    ];
  }
  async sync(scopes = Object.keys({ app: 1, ...this.store })) {
    for (const scope of scopes) {
      await syncScope({
        scope,
        state: (this.scopes[scope] ??= emptyScope()),
        transport: this.folder.transport(),
        adapters: this.adapters(scope),
        clock: this.clock,
        device: this.id,
        now: () => this.folder.now,
      });
    }
  }
}

const clone = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));

export class Trace {
  steps = [];
  seen = new Map();
}

export class Recorder {
  constructor(trace, folder, device = PHONE, actor = "phone") {
    this.trace = trace;
    this.folder = folder;
    this.device = device;
    this.actor = actor;
    this.stateJSON = null;
    this.journal = {};
    this.failWrite = null;
    this.failSave = false;
  }
  host() {
    return {
      chainStatus: () => (this.folder.chain ? "ok" : "missing"),
      read: (scope, known) => JSON.stringify(this.folder.listing(scope, JSON.parse(known))),
      write: (scope, payload) => {
        if (this.failWrite === "before") throw new Error("disk full");
        const id = this.folder.add(scope, payload);
        if (this.failWrite === "after") throw new Error("crashed after the move");
        return id;
      },
      remove: () => {
        throw new Error("the phone never removes a file");
      },
      persistJournal: (scope, batches) => {
        const list = (this.journal[scope] ??= []);
        for (const f of JSON.parse(batches).map((raw) => JSON.parse(raw))) if (!list.some((x) => x.seq === f.seq)) list.push(f);
        return "ok";
      },
      saveState: (json, seqs) => {
        if (this.failSave) return "failed";
        this.stateJSON = json;
        const saved = JSON.parse(seqs);
        for (const [scope, list] of Object.entries(this.journal)) {
          const left = list.filter((f) => f.seq > (saved[scope] ?? 0));
          if (left.length) this.journal[scope] = left;
          else delete this.journal[scope];
        }
        return "ok";
      },
    };
  }
  external() {
    const now = this.folder.entries();
    const added = [];
    const removed = [];
    for (const [k, e] of now) {
      const before = this.trace.seen.get(k);
      if (!before || before.payload !== e.payload || before.partial !== e.partial) added.push({ scope: e.scope, id: e.id, payload: e.payload, partial: !!e.partial });
    }
    for (const [k, e] of this.trace.seen) if (!now.has(k)) removed.push({ scope: e.scope, id: e.id });
    return { added, removed, counter: this.folder.counter, chain: this.folder.chain, now: this.folder.now };
  }
  async step(op, input, run) {
    globalThis.__host = this.host();
    const external = this.external();
    const before = this.folder.entries();
    const options = { failWrite: this.failWrite, failSave: this.failSave };
    let result;
    let error = null;
    try {
      result = await run();
    } catch (e) {
      error = String(e?.message ?? e);
    }
    const wrote = [];
    for (const [k, e] of this.folder.entries()) if (!before.has(k)) wrote.push({ scope: e.scope, id: e.id, payload: e.payload });
    this.trace.seen = this.folder.entries();
    let state = null;
    try {
      state = clone(loaded());
    } catch {
      state = null;
    }
    const persisted = this.stateJSON ? JSON.parse(this.stateJSON) : null;
    const same = persisted !== null && state !== null && canonical(persisted) === canonical(state);
    this.trace.steps.push({ actor: this.actor, device: this.device, op, input: clone(input), options, external, result: clone(result), error, wrote, state, persisted: same ? "state" : persisted, journal: clone(this.journal) });
    return result;
  }
  launch(extra = {}) {
    const input = { device: this.device, state: this.stateJSON ? JSON.parse(this.stateJSON) : null, journal: clone(this.journal), fresh: !this.stateJSON, ...extra };
    return this.step("load", input, () => companionLoad(clone(input)));
  }
  loadWith(input) {
    return this.step("load", input, () => companionLoad(clone(input)));
  }
  cycle(input) {
    const full = { now: this.folder.now, ...input };
    return this.step("cycle", full, () => cycle.runCompanionCycle(clone(full)));
  }
  call(op, input) {
    const fns = {
      send: cycle.companionSend,
      acknowledge: cycle.companionAcknowledge,
      removalsDone: cycle.companionRemovalsDone,
      addBookmark: cycle.companionAddBookmark,
      removeBookmark: cycle.companionRemoveBookmark,
      saveLogin: companionSaveLogin,
      sendPublished: companionSendPublished,
      changeFolder: companionChangeFolder,
      forgetView: companionForgetView,
      view: cycle.companionView,
    };
    return this.step(op, input, () => fns[op](clone(input)));
  }
  persist(state) {
    return this.step("persist", state, () => {
      this.stateJSON = JSON.stringify(state);
      return true;
    });
  }
}
