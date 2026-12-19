import { OptOuts, classify, documentKey, isPdfMime, sameDocument } from "./detect.ts";
import type { TabLike } from "./detect.ts";

export const VIEW = "src/viewer.tsx";
export const SLOT = "content.root";
export const PRIORITY = 100;

export type SlotSpec = { slot: string; key: string; mode: "replace"; priority: number; view: string; props: { tabId: string } };

export type WatchHost = {
  list(): TabLike[];
  contentType(tabId: string): Promise<{ mimeType: string | null } | null>;
  registerSlot(spec: SlotSpec): Promise<unknown>;
  unregister(handle: unknown): Promise<unknown>;
};

export type WatchDocs = {
  open(tabId: string, url: string): unknown;
  close(tabId: string): unknown;
};

type Mounted = { handle: unknown; url: string };
type Probe = { url: string; pdf: boolean };

export class Watcher {
  readonly optOuts: OptOuts;
  private readonly host: WatchHost;
  private readonly docs: WatchDocs;
  private readonly mounted = new Map<string, Mounted>();
  private readonly parked = new Map<string, string>();
  private readonly probes = new Map<string, Probe>();
  private readonly queues = new Map<string, Promise<void>>();
  private readonly latest = new Map<string, number>();
  private ticket = 0;

  constructor(host: WatchHost, docs: WatchDocs, optOuts: OptOuts = new OptOuts()) {
    this.host = host;
    this.docs = docs;
    this.optOuts = optOuts;
  }

  start(): Promise<void> {
    return Promise.all(this.host.list().map((tab) => this.consider(tab))).then(() => {});
  }

  isParked(tabId: string): boolean {
    return this.parked.has(tabId);
  }

  isMounted(tabId: string): boolean {
    return this.mounted.has(tabId);
  }

  mountedUrl(tabId: string): string | null {
    return this.mounted.get(tabId)?.url ?? null;
  }

  mountedCount(): number {
    return this.mounted.size;
  }

  consider(tab: TabLike): Promise<void> {
    const ticket = ++this.ticket;
    this.latest.set(tab.id, ticket);
    const snapshot = { ...tab };
    return this.enqueue(tab.id, () => (this.latest.get(tab.id) === ticket ? this.decide(snapshot) : Promise.resolve()));
  }

  closed(tabId: string): Promise<void> {
    this.latest.delete(tabId);
    this.probes.delete(tabId);
    this.optOuts.clear(tabId);
    const done = this.enqueue(tabId, () => this.release(tabId));
    return done.then(() => {
      if (!this.latest.has(tabId)) this.queues.delete(tabId);
    });
  }

  async toggleOriginal(tabId: string): Promise<"original" | "viewer" | null> {
    const tab = this.host.list().find((entry) => entry.id === tabId);
    const url = tab?.url ?? this.mounted.get(tabId)?.url ?? "";
    if (this.mounted.has(tabId)) {
      this.optOuts.set(tabId, url);
      await this.enqueue(tabId, () => this.release(tabId, true));
      return "original";
    }
    if (this.optOuts.holds(tabId) && tab) {
      this.optOuts.clear(tabId);
      await this.consider(tab);
      return "viewer";
    }
    return null;
  }

  async stop(): Promise<void> {
    const tabs = [...new Set([...this.mounted.keys(), ...this.parked.keys()])];
    await Promise.all(tabs.map((tabId) => this.enqueue(tabId, () => this.release(tabId))));
  }

  private enqueue(tabId: string, work: () => Promise<void>): Promise<void> {
    const previous = this.queues.get(tabId) ?? Promise.resolve();
    const next = previous.then(work, work).catch(() => {});
    this.queues.set(tabId, next);
    return next;
  }

  private async decide(tab: TabLike): Promise<void> {
    const url = tab.url ?? "";
    this.optOuts.forgetIfMoved(tab.id, url);
    if (url && this.optOuts.has(tab.id, url)) {
      await this.release(tab.id, true);
      return;
    }
    const verdict = classify(tab, this.optOuts);
    if (verdict === "pdf") {
      await this.mount(tab.id, url);
      return;
    }
    if (verdict === "no") {
      await this.release(tab.id);
      return;
    }
    const current = this.mounted.get(tab.id);
    if (current && sameDocument(current.url, url)) return;
    const probe = this.probes.get(tab.id);
    if (probe && probe.url === documentKey(url)) {
      if (probe.pdf) await this.mount(tab.id, url);
      else await this.release(tab.id);
      return;
    }
    const info = await this.host.contentType(tab.id).catch(() => null);
    const mime = info?.mimeType ?? null;
    if (mime) this.probes.set(tab.id, { url: documentKey(url), pdf: isPdfMime(mime) });
    if (isPdfMime(mime)) await this.mount(tab.id, url);
    else if (mime || !tab.loading) await this.release(tab.id);
  }

  private async mount(tabId: string, url: string): Promise<void> {
    const current = this.mounted.get(tabId);
    if (current) {
      if (!sameDocument(current.url, url)) {
        current.url = url;
        this.docs.open(tabId, url);
      }
      return;
    }
    const parked = this.parked.get(tabId);
    this.parked.delete(tabId);
    if (parked !== undefined && !sameDocument(parked, url)) await this.docs.close(tabId);
    this.docs.open(tabId, url);
    let handle: unknown;
    try {
      handle = await this.host.registerSlot({ slot: SLOT, key: tabId, mode: "replace", priority: PRIORITY, view: VIEW, props: { tabId } });
    } catch {
      this.docs.close(tabId);
      return;
    }
    this.mounted.set(tabId, { handle, url });
  }

  private async release(tabId: string, keepDocument = false): Promise<void> {
    const current = this.mounted.get(tabId);
    if (current) {
      this.mounted.delete(tabId);
      await this.host.unregister(current.handle).catch(() => {});
      if (keepDocument) {
        this.parked.set(tabId, current.url);
        return;
      }
    } else if (keepDocument || !this.parked.has(tabId)) {
      return;
    }
    this.parked.delete(tabId);
    await this.docs.close(tabId);
  }
}
