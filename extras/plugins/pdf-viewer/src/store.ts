import { RpcError, isPasswordError, messageOf } from "./client.ts";
import type { FindProgress, TileEvent } from "./client.ts";
import { documentKey, fileNameOf, localPathOf, pageFragment } from "./detect.ts";
import {
  DEFAULT_ARRANGE,
  GAP,
  anchorScroll,
  autoPerRow,
  clampScroll,
  clampZoom,
  computeLayout,
  fitPageZoom,
  fitWidthZoom,
  isGrid,
  pageAt,
  pageRect,
  planTiles,
  previewJob,
  range,
  revealScroll,
  stepZoom,
  windowBase,
} from "./layout.ts";
import type { Arrange, Layout, Plan, TileJob } from "./layout.ts";
import { engineTheme, parseAnnots, parseAttachments, parseEdit, parseFields, parseFindMatches, parseFlow, parseInfo, parseLayers, parseLinks, parseOutline, parseSelection, parseThumb, sameTheme } from "./parse.ts";
import type {
  Annot,
  Attachment,
  DocInfo,
  Draft,
  EditResult,
  FieldEdit,
  FindState,
  FlowBlock,
  FormField,
  Granularity,
  Layer,
  Link,
  MarkupTool,
  Mode,
  Notice,
  OutlineItem,
  Paper,
  Point,
  Prefs,
  Problem,
  Rect,
  RowSetting,
  SavedSignature,
  ScrollTarget,
  Selection,
  SidebarTab,
  SignatureSheet,
  Size,
  Status,
  Stroke,
  Thumb,
  Tile,
  Tool,
  Viewport,
  ZoomMode,
} from "./types.ts";

export type Engine = {
  request<T = unknown>(method: string, params?: Record<string, unknown>, options?: { timeoutMs?: number }): Promise<T>;
  onTile(listener: (event: TileEvent) => void): () => void;
  onFind(listener: (event: FindProgress) => void): () => void;
  onRestart(listener: () => void): () => void;
};

export type Services = {
  engine: Engine;
  saveDocument(tabId: string, path: string): Promise<unknown>;
  fetchToFile(url: string, path: string): Promise<unknown>;
  stagingPath(name: string): Promise<string>;
  remove(path: string): Promise<unknown>;
  readPref(key: string): Promise<unknown>;
  writePref(key: string, value: unknown): Promise<unknown>;
  copy(text: string): Promise<unknown>;
  chooseSavePath(name: string, extensions: string[]): Promise<string | null>;
  print(path: string): Promise<unknown>;
  openUrl(url: string): Promise<unknown>;
  defer(run: () => void, ms: number): unknown;
  cancel(handle: unknown): void;
  now(): number;
};

export const DEFAULT_PREFS: Prefs = {
  paper: "light",
  perRow: 1,
  zoomMode: "auto",
  readPaper: "light",
  readSize: 17,
  color: "#ffd400",
  sidebarOpen: false,
  cover: false,
  r2l: false,
};

export const HIGHLIGHT_COLORS = ["#ffd400", "#5fd068", "#4cc2ff", "#ff6fb5", "#b28dff", "#ff8a3d"];
export const READ_SIZES = [14, 15, 16, 17, 19, 21, 24];
export const TILE_CACHE = 768;
export const TILE_BATCH = 160;
export const THUMB_WIDTH = 296;
export const FIND_DEBOUNCE = 180;
export const PLAN_THROTTLE = 24;
export const SIGNATURE_WIDTH = 160;
export const NOTICE_MS = 2400;
export const TOP_INSET = 60;

const WIDE_PAGE = 0.5;

export function emptyFind(): FindState {
  return { open: false, query: "", caseSensitive: false, wholeWord: false, regex: false, searchId: null, matches: [], active: -1, scanned: 0, total: 0, done: true, focusNonce: 0 };
}

export function hashText(value: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < value.length; i++) {
    hash ^= value.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

function keyRev(key: string): number | null {
  const match = /^\d+\.(\d+):/.exec(key);
  return match ? Number(match[1]) : null;
}

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

function inside(point: Point, rect: Rect): boolean {
  return point.x >= rect.x && point.x <= rect.x + rect.w && point.y >= rect.y && point.y <= rect.y + rect.h;
}

function normalizedRect(a: Point, b: Point): Rect {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) };
}

export type PointerInput = { page: number; point: Point; clickCount: number; shift: boolean; pressed: boolean };

export class DocumentStore {
  readonly tabId: string;
  readonly registry: Registry;
  url = "";
  name = "Document.pdf";
  path: string | null = null;
  sourcePath: string | null = null;
  savePath: string | null = null;
  status: Status = "idle";
  problem: Problem | null = null;
  passwordWrong = false;
  info: DocInfo | null = null;
  sizes: Size[] = [];
  docId: string | null = null;
  viewport: Viewport = { width: 0, height: 0, scale: 2 };
  inset = TOP_INSET;
  scroll: Point = { x: 0, y: 0 };
  scrollBase = 0;
  target: ScrollTarget = { top: 0, left: 0, nonce: 0 };
  zoom = 1;
  zoomMode: ZoomMode;
  perRow: RowSetting;
  cover: boolean;
  r2l: boolean;
  page = 0;
  paper: Paper;
  tiles = new Map<string, Tile>();
  thumbs = new Map<number, Thumb>();
  plan: Plan | null = null;
  sidebarOpen: boolean;
  sidebarTab: SidebarTab = "pages";
  tool: Tool = "select";
  color: string;
  inkWidth = 2;
  stroke: Stroke | null = null;
  drag: { page: number; from: Point; to: Point } | null = null;
  selection: Selection | null = null;
  find: FindState = emptyFind();
  outline: OutlineItem[] | null = null;
  outlineLoading = false;
  annots: Annot[] = [];
  layers: Layer[] = [];
  fields: FormField[] = [];
  attachments: Attachment[] = [];
  links = new Map<number, Link[]>();
  flow: FlowBlock[] | null = null;
  flowLoading = false;
  mode: Mode = "page";
  readPaper: Paper;
  readSize: number;
  dirty = false;
  canUndo = false;
  canRedo = false;
  busy: string | null = null;
  draft: Draft | null = null;
  signatureSheet: SignatureSheet | null = null;
  fieldEdit: FieldEdit | null = null;
  notice: Notice | null = null;
  initialPage: number | null = null;
  version = 0;
  private password: string | null = null;
  private retrySave: { path: string; copy: boolean } | null = null;
  private staged: string | null = null;
  private loadToken = 0;
  private revs = new Map<number, number>();
  private sentSignature = "";
  private planHandle: unknown = null;
  private flushHandle: unknown = null;
  private findHandle: unknown = null;
  private noticeHandle: unknown = null;
  private searchCounter = 0;
  private tileGeneration = 0;
  private thumbsInFlight = new Set<number>();
  private linksInFlight = new Set<number>();
  private selectRunning: Promise<void> | null = null;
  private selectQueued: { page: number; from: Point; to: Point; granularity: Granularity } | null = null;
  private baseRev = 0;
  private sizesStamp = 0;
  private press: { page: number; at: Point; moved: boolean; link: Link | null; clickCount: number } | null = null;
  private cachedLayout: { signature: string; layout: Layout } | null = null;
  private readonly views = new Map<string, (version: number) => void>();

  constructor(tabId: string, registry: Registry) {
    this.tabId = tabId;
    this.registry = registry;
    const prefs = registry.prefs;
    this.zoomMode = prefs.zoomMode;
    this.perRow = prefs.perRow;
    this.cover = prefs.cover;
    this.r2l = prefs.r2l;
    this.paper = prefs.paper;
    this.sidebarOpen = prefs.sidebarOpen;
    this.color = prefs.color;
    this.readPaper = prefs.readPaper;
    this.readSize = prefs.readSize;
  }

  private get services(): Services {
    return this.registry.services;
  }

  bind(viewKey: string, listener: (version: number) => void): () => void {
    this.views.set(viewKey, listener);
    return () => {
      if (this.views.get(viewKey) === listener) this.views.delete(viewKey);
    };
  }

  viewCount(): number {
    return this.views.size;
  }

  changed(): void {
    this.version++;
    if (this.flushHandle !== null) return;
    this.flushHandle = this.services.defer(() => {
      this.flushHandle = null;
      for (const listener of [...this.views.values()]) listener(this.version);
    }, 0);
  }

  async load(url: string): Promise<void> {
    const token = ++this.loadToken;
    await this.closeDocument();
    if (token !== this.loadToken) return;
    this.discard(this.staged);
    this.staged = null;
    this.path = null;
    this.sourcePath = null;
    this.url = url;
    this.name = fileNameOf(url);
    this.initialPage = pageFragment(url);
    this.status = "loading";
    this.problem = null;
    this.password = null;
    this.passwordWrong = false;
    this.resetDocumentState();
    this.changed();
    try {
      const local = localPathOf(url);
      let path = local;
      if (!path) {
        path = await this.services.stagingPath(`${hashText(documentKey(url))}-${hashText(this.tabId)}-${token}.pdf`);
        await this.stage(url, path);
        if (token !== this.loadToken) {
          this.discard(path);
          return;
        }
        this.staged = path;
      }
      if (token !== this.loadToken) return;
      this.path = path;
      this.sourcePath = local;
      await this.openPath(token);
    } catch (error) {
      if (token !== this.loadToken) return;
      this.fail("open", "Couldn't open PDF", error, true);
    }
  }

  private async stage(url: string, path: string): Promise<void> {
    const copied = await this.services.saveDocument(this.tabId, path).then(
      () => true,
      () => false,
    );
    if (copied) return;
    try {
      const result = (await this.services.fetchToFile(url, path)) as { status?: unknown } | null;
      const status = typeof result?.status === "number" ? result.status : 0;
      if (status < 200 || status >= 300) throw new Error(status ? `The server answered ${status}, so the PDF couldn't be downloaded.` : "The PDF couldn't be downloaded.");
    } catch (error) {
      this.discard(path);
      throw error;
    }
  }

  private discard(path: string | null): void {
    if (path) void this.services.remove(path).catch(() => {});
  }

  async submitPassword(password: string): Promise<void> {
    if (this.status !== "password") return;
    this.password = password;
    this.status = "loading";
    this.changed();
    await this.openPath(this.loadToken);
  }

  cancelPassword(): void {
    this.status = "error";
    this.problem = { kind: "open", title: "Couldn't open PDF", message: "This PDF needs its password to open.", retry: true };
    this.changed();
  }

  async retry(): Promise<void> {
    const problem = this.problem;
    this.problem = null;
    if (!problem || problem.kind === "open") {
      await this.load(this.url);
      return;
    }
    this.changed();
    if (problem.kind === "save") await (this.retrySave ? this.saveTo(this.retrySave.path, this.retrySave.copy) : this.save(false));
    else if (problem.kind === "print") await this.print();
    else if (problem.kind === "export") await this.exportMarkdown();
    else if (problem.kind === "ocr") await this.runOcr(this.page);
  }

  dismissProblem(): void {
    this.problem = null;
    if (this.status === "error" && this.docId) this.status = "ready";
    this.changed();
  }

  async dispose(): Promise<void> {
    this.loadToken++;
    this.views.clear();
    for (const handle of [this.planHandle, this.findHandle, this.flushHandle, this.noticeHandle]) if (handle !== null) this.services.cancel(handle);
    this.planHandle = this.findHandle = this.flushHandle = this.noticeHandle = null;
    await this.closeDocument();
    this.discard(this.staged);
    this.staged = null;
    this.status = "idle";
  }

  async reopen(): Promise<void> {
    if (!this.path || this.status === "idle") return;
    const lostEdits = this.dirty;
    const page = this.page;
    if (this.docId) this.registry.unroute(this.docId);
    this.docId = null;
    this.clearRenders();
    this.initialPage = page;
    this.status = "loading";
    this.changed();
    await this.openPath(this.loadToken);
    if (lostEdits && (this.status as Status) === "ready") {
      this.problem = { kind: "edit", title: "The PDF engine restarted", message: "Changes you hadn't saved were lost.", retry: false };
      this.changed();
    }
  }

  private async closeDocument(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    this.registry.unroute(docId);
    this.docId = null;
    await this.services.engine.request("close", { docId }).catch(() => {});
  }

  private resetDocumentState(): void {
    this.info = null;
    this.sizes = [];
    this.docId = null;
    this.clearRenders();
    this.selection = null;
    this.find = emptyFind();
    this.outline = null;
    this.annots = [];
    this.layers = [];
    this.fields = [];
    this.attachments = [];
    this.flow = null;
    this.mode = "page";
    this.dirty = false;
    this.canUndo = false;
    this.canRedo = false;
    this.draft = null;
    this.signatureSheet = null;
    this.fieldEdit = null;
    this.savePath = null;
    this.scroll = { x: 0, y: 0 };
    this.scrollBase = 0;
    this.page = 0;
    this.cachedLayout = null;
  }

  private clearRenders(): void {
    this.tiles.clear();
    this.thumbs.clear();
    this.links.clear();
    this.thumbsInFlight.clear();
    this.linksInFlight.clear();
    this.sentSignature = "";
    this.plan = null;
  }

  private async openPath(token: number): Promise<void> {
    try {
      const params: Record<string, unknown> = { path: this.path };
      if (this.password !== null) params.password = this.password;
      const raw = await this.services.engine.request("open", params, { timeoutMs: 60000 });
      const info = parseInfo(raw);
      if (token !== this.loadToken) {
        if (info.docId) await this.services.engine.request("close", { docId: info.docId }).catch(() => {});
        return;
      }
      this.adopt(info);
    } catch (error) {
      if (token !== this.loadToken) return;
      const password = isPasswordError(error);
      if (password) {
        this.status = "password";
        this.passwordWrong = password === "wrong" || this.password !== null;
        this.password = null;
        this.changed();
        return;
      }
      this.fail("open", "Couldn't open PDF", error, true);
    }
  }

  private adopt(info: DocInfo): void {
    this.info = info;
    this.docId = info.docId;
    this.sizes = info.pages;
    this.status = "ready";
    this.passwordWrong = false;
    this.cachedLayout = null;
    this.registry.route(info.docId, this);
    if (this.viewport.width > 0) this.settleInitialView();
    this.changed();
    void this.loadAnnots();
    if (info.hasForms) void this.loadFields();
    if (info.hasLayers) void this.loadLayers();
    if (info.attachments > 0) void this.loadAttachments();
    if (info.hasOutline) void this.loadOutline(false);
  }

  private fail(kind: Problem["kind"], title: string, error: unknown, fatal: boolean): void {
    this.problem = { kind, title, message: friendly(error), retry: kind !== "edit" && kind !== "find" };
    if (fatal) this.status = "error";
    this.busy = null;
    this.changed();
  }

  showNotice(text: string): void {
    this.notice = { text, at: this.services.now() };
    if (this.noticeHandle !== null) this.services.cancel(this.noticeHandle);
    this.noticeHandle = this.services.defer(() => {
      this.noticeHandle = null;
      this.notice = null;
      this.changed();
    }, NOTICE_MS);
    this.changed();
  }

  arrange(): Arrange {
    const perRow = this.perRow === "auto" ? autoPerRow(this.sizes, this.zoom, this.viewport.width) : this.perRow;
    return { perRow, cover: this.cover, r2l: this.r2l };
  }

  layout(): Layout {
    const arrange = this.arrange();
    const signature = `${this.zoom}|${arrange.perRow}|${arrange.cover}|${arrange.r2l}|${this.viewport.width}|${this.viewport.height}|${this.viewport.scale}|${this.sizes.length}|${this.sizesStamp}`;
    if (this.cachedLayout && this.cachedLayout.signature === signature) return this.cachedLayout.layout;
    const layout = computeLayout(this.sizes, this.zoom, [this.viewport.width, this.viewport.height], this.viewport.scale, arrange);
    this.cachedLayout = { signature, layout };
    return layout;
  }

  private fitZoom(mode: ZoomMode, page: number): number {
    const view: [number, number] = [Math.max(1, this.viewport.width), Math.max(1, this.viewport.height - this.inset + GAP)];
    const arrange = { ...DEFAULT_ARRANGE, perRow: this.perRow === "auto" ? 1 : this.perRow, cover: this.cover };
    if (mode === "fitPage") return fitPageZoom(this.sizes, arrange, page, view);
    const width = fitWidthZoom(this.sizes, arrange, page, view[0]);
    if (mode === "fitWidth") return width;
    const size = this.sizes[page] ?? { w: 612, h: 792 };
    const wide = size.w > size.h * (1 + WIDE_PAGE);
    return clampZoom(Math.min(width, wide ? width : Math.max(1, Math.min(1.5, width))));
  }

  private settleInitialView(): void {
    if (this.zoomMode !== "custom") this.zoom = this.fitZoom(this.zoomMode, this.initialPage ?? 0);
    this.cachedLayout = null;
    if (this.initialPage !== null) {
      const page = Math.min(this.initialPage, Math.max(0, this.sizes.length - 1));
      this.initialPage = null;
      this.goToPage(page);
    }
    this.schedulePlan();
  }

  setViewport(event: { scrollTop: number; scrollLeft: number; viewportWidth: number; viewportHeight: number; scaleFactor?: number }): void {
    const width = Math.max(0, event.viewportWidth);
    const height = Math.max(0, event.viewportHeight);
    const scale = event.scaleFactor && event.scaleFactor > 0 ? event.scaleFactor : this.viewport.scale;
    const resized = width !== this.viewport.width || height !== this.viewport.height || scale !== this.viewport.scale;
    const first = this.viewport.width === 0 && width > 0;
    this.viewport = { width, height, scale };
    this.scroll = { x: Math.max(0, event.scrollLeft), y: Math.max(0, event.scrollTop) + this.scrollBase - this.inset };
    if (this.status !== "ready") return;
    if (first) {
      this.settleInitialView();
      this.changed();
      return;
    }
    if (resized && this.zoomMode !== "custom") {
      const page = this.page;
      this.zoom = this.fitZoom(this.zoomMode, page);
      this.cachedLayout = null;
      this.goToPage(page);
    }
    this.keepWindow();
    this.updatePage();
    this.schedulePlan();
    this.changed();
  }

  private keepWindow(): void {
    const top = this.scroll.y + this.inset;
    const base = windowBase(this.layout().height + this.inset, top, this.viewport.height, this.scrollBase);
    if (base === this.scrollBase) return;
    this.scrollBase = base;
    this.target = { top, left: this.scroll.x, nonce: this.target.nonce + 1 };
  }

  private updatePage(): void {
    if (!this.sizes.length) return;
    const layout = this.layout();
    const next = pageAt(layout, this.scroll.y + this.inset + (this.viewport.height - this.inset) / 3);
    if (next !== this.page) {
      this.page = next;
      this.changed();
    }
  }

  scrollTo(point: Point): void {
    const layout = this.layout();
    const clamped = clampScroll(layout, { x: point.x, y: point.y + this.inset }, [this.viewport.width, this.viewport.height - this.inset]);
    this.scroll = { x: clamped.x, y: clamped.y - this.inset };
    this.scrollBase = windowBase(layout.height + this.inset, clamped.y, this.viewport.height, this.scrollBase);
    this.target = { top: clamped.y, left: clamped.x, nonce: this.target.nonce + 1 };
    this.updatePage();
    this.schedulePlan();
    this.changed();
  }

  pageScroll(layout: Layout, page: number): number {
    if (!layout.rowTops.length || layout.rowTops[page] === layout.rowTops[0]) return -this.inset;
    return layout.rowTops[page] - this.inset - 4;
  }

  goToPage(page: number): void {
    if (!this.sizes.length) return;
    const at = Math.min(Math.max(0, Math.round(page)), this.sizes.length - 1);
    const layout = this.layout();
    this.page = at;
    const rect = pageRect(layout, at);
    const left = rect.w > this.viewport.width ? rect.x - GAP : this.scroll.x;
    this.scrollTo({ x: left, y: this.pageScroll(layout, at) });
    this.page = at;
  }

  stepPage(direction: 1 | -1): void {
    const layout = this.layout();
    const perRow = Math.max(1, layout.arrange.perRow);
    let target = this.page + direction * perRow;
    if (direction > 0) {
      const top = layout.rowTops[this.page];
      let next = this.page;
      while (next < this.sizes.length && layout.rowTops[next] === top) next++;
      target = next;
    } else {
      const top = layout.rowTops[this.page];
      const current = this.pageScroll(layout, this.page);
      if (this.scroll.y > current + 1) target = this.page;
      else {
        let previous = this.page;
        while (previous > 0 && layout.rowTops[previous - 1] === top) previous--;
        target = previous - 1;
      }
    }
    this.goToPage(Math.min(Math.max(0, target), this.sizes.length - 1));
  }

  scrollScreen(direction: 1 | -1): void {
    this.scrollTo({ x: this.scroll.x, y: this.scroll.y + direction * Math.max(40, this.viewport.height - 48) });
  }

  setZoom(zoom: number, anchor?: Point): void {
    if (!this.sizes.length) {
      this.zoom = clampZoom(zoom);
      return;
    }
    const before = this.layout();
    if (this.perRow !== "auto" && isGrid(before.arrange)) this.perRow = "auto";
    this.zoom = clampZoom(zoom);
    this.zoomMode = "custom";
    this.cachedLayout = null;
    const after = this.layout();
    const point = anchor ?? { x: this.viewport.width / 2, y: this.viewport.height / 3 };
    this.scrollTo(anchorScroll(before, after, this.scroll, point));
  }

  zoomBy(factor: number, anchor?: Point): void {
    if (!Number.isFinite(factor) || factor <= 0) return;
    this.setZoom(this.layout().zoom * factor, anchor);
  }

  zoomStep(direction: 1 | -1): void {
    this.setZoom(stepZoom(this.layout().zoom, direction));
  }

  setZoomMode(mode: ZoomMode): void {
    const page = this.page;
    this.zoomMode = mode;
    if (mode === "custom") this.zoom = 1;
    else this.zoom = this.fitZoom(mode, page);
    if (this.perRow !== "auto" && this.perRow >= 4) this.perRow = 1;
    this.cachedLayout = null;
    this.registry.savePrefs({ zoomMode: mode === "custom" ? "auto" : mode });
    this.goToPage(page);
  }

  cycleZoom(): void {
    const order: ZoomMode[] = ["fitWidth", "fitPage", "custom"];
    const current = this.zoomMode === "custom" && Math.abs(this.layout().zoom - 1) > 0.001 ? -1 : order.indexOf(this.zoomMode);
    const next = order[(current + 1 + order.length) % order.length] ?? "fitWidth";
    this.setZoomMode(next);
  }

  setPerRow(perRow: RowSetting): void {
    const page = this.page;
    this.perRow = perRow;
    if (perRow !== "auto" && perRow <= 2 && this.zoomMode !== "custom") this.zoom = this.fitZoom(this.zoomMode, page);
    this.cachedLayout = null;
    this.registry.savePrefs({ perRow });
    this.goToPage(page);
  }

  toggleCover(): void {
    this.cover = !this.cover;
    this.cachedLayout = null;
    this.registry.savePrefs({ cover: this.cover });
    this.goToPage(this.page);
  }

  toggleR2l(): void {
    this.r2l = !this.r2l;
    this.cachedLayout = null;
    this.registry.savePrefs({ r2l: this.r2l });
    this.changed();
    this.schedulePlan();
  }

  rev(page: number): number {
    return this.baseRev + (this.revs.get(page) ?? 0);
  }

  schedulePlan(): void {
    if (this.planHandle !== null) return;
    this.planHandle = this.services.defer(() => {
      this.planHandle = null;
      void this.runPlan();
    }, PLAN_THROTTLE);
  }

  async runPlan(): Promise<void> {
    if (this.status !== "ready" || !this.docId || this.viewport.width <= 0 || this.mode !== "page") return;
    const layout = this.layout();
    const plan = planTiles(layout, this.scroll, [this.viewport.width, this.viewport.height], (page) => this.rev(page));
    this.plan = plan;
    for (let page = plan.visible[0]; page < plan.visible[1]; page++) void this.loadLinks(page);
    const missing: TileJob[] = [];
    for (const job of plan.jobs) {
      if (!this.tiles.has(job.key)) missing.push(job);
      if (missing.length >= TILE_BATCH) break;
    }
    this.evict(plan.show);
    const signature = missing.map((job) => job.key).join(",");
    if (signature === this.sentSignature) return;
    this.sentSignature = signature;
    if (!missing.length) return;
    const docId = this.docId;
    try {
      const theme = engineTheme(this.paper);
      const generation = ++this.tileGeneration;
      const jobs = missing.map((job) => ({ key: job.key, page: job.page, scaleQ: job.scaleQ, col: job.col, row: job.row, preview: job.preview, theme }));
      await this.services.engine.request("renderTiles", { docId, generation, theme, jobs });
    } catch {
      if (this.sentSignature === signature) this.sentSignature = "";
    }
  }

  private evict(keep: Set<string>): void {
    if (this.tiles.size <= TILE_CACHE) return;
    const old = [...this.tiles.values()].filter((tile) => !keep.has(tile.key)).sort((a, b) => a.at - b.at);
    for (const tile of old) {
      if (this.tiles.size <= TILE_CACHE) break;
      this.tiles.delete(tile.key);
    }
  }

  takeTile(event: TileEvent): void {
    if (event.docId !== this.docId || !sameTheme(event.theme, this.paper)) return;
    const key = event.key || (event.preview ? `${event.page}.${this.rev(event.page)}:${event.scaleQ}:p` : `${event.page}.${this.rev(event.page)}:${event.scaleQ}:${event.col}:${event.row}`);
    const rev = keyRev(key);
    if (rev !== null && rev !== this.rev(event.page)) return;
    this.tiles.set(key, { ...event, key, at: this.services.now() });
    this.changed();
  }

  previewFor(page: number): Tile | null {
    const layout = this.layout();
    const wanted = this.tiles.get(previewJob(layout, page, this.rev(page)).key);
    if (wanted) return wanted;
    let best: Tile | null = null;
    for (const tile of this.tiles.values()) {
      if (tile.page === page && tile.preview && (!best || tile.scaleQ > best.scaleQ)) best = tile;
    }
    return best;
  }

  sharpTilesFor(page: number): Tile[] {
    const out: Tile[] = [];
    for (const tile of this.tiles.values()) if (tile.page === page && !tile.preview) out.push(tile);
    const layout = this.layout();
    const current = Math.max(1, Math.round(layout.zoom * layout.scale * 256));
    return out.sort((a, b) => Number(a.scaleQ === current) - Number(b.scaleQ === current) || a.at - b.at);
  }

  private invalidatePages(pages: number[]): void {
    const set = new Set(pages);
    for (const page of set) this.revs.set(page, (this.revs.get(page) ?? 0) + 1);
    for (const [key, tile] of this.tiles) if (set.has(tile.page)) this.tiles.delete(key);
    for (const page of set) {
      this.thumbs.delete(page);
      this.links.delete(page);
    }
    this.sentSignature = "";
    this.schedulePlan();
  }

  private invalidateAll(): void {
    const pages = this.sizes.map((_, index) => index);
    this.invalidatePages(pages);
    this.thumbs.clear();
  }

  async requestThumbs(from: number, to: number): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    const pages: number[] = [];
    for (let page = Math.max(0, from); page < Math.min(to, this.sizes.length); page++) {
      if (!this.thumbs.has(page) && !this.thumbsInFlight.has(page)) pages.push(page);
    }
    for (const page of pages) this.thumbsInFlight.add(page);
    const paper = this.paper;
    await Promise.all(
      pages.map(async (page) => {
        try {
          const thumb = parseThumb(await this.services.engine.request("renderThumbnail", { docId, page, maxPx: THUMB_WIDTH, theme: engineTheme(paper) }));
          if (docId === this.docId && paper === this.paper && thumb) {
            this.thumbs.set(page, thumb);
            this.changed();
          }
        } catch {
          return;
        } finally {
          this.thumbsInFlight.delete(page);
        }
      }),
    );
  }

  setPaper(paper: Paper): void {
    if (paper === this.paper) return;
    this.paper = paper;
    this.clearRenders();
    this.registry.savePrefs({ paper });
    this.schedulePlan();
    this.changed();
  }

  toggleSidebar(): void {
    this.sidebarOpen = !this.sidebarOpen;
    this.registry.savePrefs({ sidebarOpen: this.sidebarOpen });
    this.changed();
  }

  setSidebarTab(tab: SidebarTab): void {
    this.sidebarTab = tab;
    this.sidebarOpen = true;
    if (tab === "outline" && this.outline === null) void this.loadOutline(false);
    if (tab === "notes") void this.loadAnnots();
    if (tab === "info" && this.info && this.info.attachments > 0 && !this.attachments.length) void this.loadAttachments();
    this.changed();
  }

  setTool(tool: Tool): void {
    this.tool = this.tool === tool && tool !== "select" ? "select" : tool;
    this.stroke = null;
    this.drag = null;
    if (this.tool !== "select" && this.tool !== "highlight" && this.tool !== "underline" && this.tool !== "strikeout") this.selection = null;
    this.changed();
  }

  setColor(color: string): void {
    this.color = color;
    this.registry.savePrefs({ color });
    this.changed();
  }

  async loadOutline(generate: boolean): Promise<void> {
    const docId = this.docId;
    if (!docId || this.outlineLoading) return;
    this.outlineLoading = true;
    this.changed();
    try {
      const result = await this.services.engine.request("outline", generate ? { docId, generate: true } : { docId }, { timeoutMs: 120000 });
      if (docId === this.docId) this.outline = parseOutline(result);
    } catch (error) {
      if (docId === this.docId) {
        this.outline = this.outline ?? [];
        if (generate) this.fail("edit", "Couldn't generate an outline", error, false);
      }
    } finally {
      this.outlineLoading = false;
      this.changed();
    }
  }

  async loadAnnots(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    try {
      const result = await this.services.engine.request("annots", { docId });
      if (docId === this.docId) {
        this.annots = parseAnnots(result);
        this.changed();
      }
    } catch {
      return;
    }
  }

  async loadLayers(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    try {
      const result = await this.services.engine.request("layers", { docId });
      if (docId === this.docId) {
        this.layers = parseLayers(result);
        this.changed();
      }
    } catch {
      return;
    }
  }

  async loadFields(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    try {
      const result = await this.services.engine.request("forms", { docId });
      if (docId === this.docId) {
        this.fields = parseFields(result);
        this.changed();
      }
    } catch {
      return;
    }
  }

  async loadAttachments(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    try {
      const result = await this.services.engine.request("attachments", { docId });
      if (docId === this.docId) {
        this.attachments = parseAttachments(result);
        this.changed();
      }
    } catch {
      return;
    }
  }

  async loadLinks(page: number): Promise<void> {
    const docId = this.docId;
    if (!docId || this.links.has(page) || this.linksInFlight.has(page)) return;
    this.linksInFlight.add(page);
    try {
      const result = await this.services.engine.request("links", { docId, page });
      if (docId === this.docId) this.links.set(page, parseLinks(result));
    } catch {
      if (docId === this.docId) this.links.set(page, []);
    } finally {
      this.linksInFlight.delete(page);
    }
  }

  async toggleLayer(id: string): Promise<void> {
    const docId = this.docId;
    const layer = this.layers.find((entry) => entry.id === id);
    if (!docId || !layer) return;
    const visible = !layer.visible;
    this.layers = this.layers.map((entry) => (entry.id === id ? { ...entry, visible } : entry));
    this.invalidateAll();
    this.changed();
    try {
      await this.services.engine.request("setLayer", { docId, id: /^\d+$/.test(id) ? Number(id) : id, visible });
      this.invalidateAll();
    } catch (error) {
      this.layers = this.layers.map((entry) => (entry.id === id ? { ...entry, visible: !visible } : entry));
      this.fail("edit", "Couldn't change the layer", error, false);
    }
    this.changed();
  }

  openFind(): void {
    this.find = { ...this.find, open: true, focusNonce: this.find.focusNonce + 1 };
    if (!this.find.query && this.selection && this.selection.text.length <= 128) this.setQuery(this.selection.text.trim());
    this.changed();
  }

  closeFind(): void {
    if (this.findHandle !== null) this.services.cancel(this.findHandle);
    this.findHandle = null;
    this.find = { ...emptyFind(), query: this.find.query, caseSensitive: this.find.caseSensitive, wholeWord: this.find.wholeWord, regex: this.find.regex };
    this.changed();
  }

  setQuery(query: string): void {
    this.find = { ...this.find, query };
    if (this.findHandle !== null) this.services.cancel(this.findHandle);
    this.findHandle = this.services.defer(() => {
      this.findHandle = null;
      void this.search();
    }, FIND_DEBOUNCE);
    this.changed();
  }

  toggleFindOption(option: "caseSensitive" | "wholeWord" | "regex"): void {
    this.find = { ...this.find, [option]: !this.find[option] };
    void this.search();
    this.changed();
  }

  async search(): Promise<void> {
    const docId = this.docId;
    const query = this.find.query;
    const searchId = ++this.searchCounter;
    if (!docId || !query.trim()) {
      this.find = { ...this.find, searchId: null, matches: [], active: -1, scanned: 0, total: 0, done: true };
      this.changed();
      return;
    }
    if (this.find.regex) {
      try {
        new RegExp(query);
      } catch {
        this.find = { ...this.find, searchId: null, matches: [], active: -1, done: true };
        this.changed();
        return;
      }
    }
    this.find = { ...this.find, searchId, matches: [], active: -1, scanned: 0, total: this.sizes.length, done: false };
    this.changed();
    try {
      const result = (await this.services.engine.request("find", {
        docId,
        searchId,
        query,
        caseSensitive: this.find.caseSensitive,
        wholeWord: this.find.wholeWord,
        regex: this.find.regex,
        startPage: this.page,
      })) as { searchId?: number | string } | null;
      if (this.find.searchId === searchId && result && result.searchId !== undefined && result.searchId !== searchId) {
        this.find = { ...this.find, searchId: result.searchId };
      }
    } catch (error) {
      if (this.find.searchId === searchId) {
        this.find = { ...this.find, done: true };
        this.fail("find", "Couldn't search this PDF", error, false);
      }
    }
  }

  takeFind(event: FindProgress): void {
    if (event.docId !== this.docId || this.find.searchId === null || String(event.searchId) !== String(this.find.searchId)) return;
    const matches = [...this.find.matches, ...parseFindMatches(event.matches)].sort((a, b) => a.page - b.page || a.index - b.index);
    let active = this.find.active;
    if (active >= 0 && this.find.matches[active]) {
      const current = this.find.matches[active];
      active = matches.findIndex((match) => match.page === current.page && match.index === current.index);
    }
    const first = active < 0 && matches.length > 0;
    if (first) {
      const at = matches.findIndex((match) => match.page >= this.page);
      active = at < 0 ? 0 : at;
    }
    this.find = { ...this.find, matches, active, scanned: event.scanned ?? this.find.scanned, total: event.total ?? this.find.total, done: !!event.done };
    if (first) this.revealMatch();
    this.changed();
  }

  stepMatch(direction: 1 | -1): void {
    const count = this.find.matches.length;
    if (!count) {
      if (this.find.query && this.find.searchId === null) void this.search();
      return;
    }
    this.find = { ...this.find, active: (this.find.active + direction + count) % count };
    this.revealMatch();
    this.changed();
  }

  private revealMatch(): void {
    const match = this.find.matches[this.find.active];
    if (!match) return;
    const rect = match.rects[0] ?? { x: 0, y: 0, w: 1, h: 1 };
    const layout = this.layout();
    this.page = match.page;
    this.scrollTo(revealScroll(layout, match.page, rect, this.scroll, [this.viewport.width, this.viewport.height]));
  }

  isPressing(): boolean {
    return this.press !== null && this.press.moved;
  }

  pointerDown(input: PointerInput): void {
    if (this.status !== "ready") return;
    const { page, point } = input;
    this.press = { page, at: point, moved: false, link: null, clickCount: input.clickCount };
    if (this.tool === "select") {
      const field = this.fieldAt(page, point);
      if (field) {
        this.press = null;
        this.activateField(field);
        return;
      }
      const link = (this.links.get(page) ?? []).find((entry) => inside(point, entry.rect)) ?? null;
      this.press.link = link;
    }
    if (this.tool === "select" || this.tool === "highlight" || this.tool === "underline" || this.tool === "strikeout") {
      if (input.clickCount >= 2) {
        this.requestSelection(page, point, point, input.clickCount >= 3 ? "line" : "word");
        return;
      }
      if (input.shift && this.selection && this.selection.page === page) {
        this.requestSelection(page, this.selection.anchor, point, "char");
        return;
      }
      if (this.selection) {
        this.selection = null;
        this.changed();
      }
      return;
    }
    if (this.tool === "ink") {
      this.stroke = { page, points: [[point.x, point.y]] };
      this.changed();
      return;
    }
    if (this.tool === "redact") {
      this.drag = { page, from: point, to: point };
      this.changed();
      return;
    }
    if (this.tool === "note" || this.tool === "text") {
      this.draft = { kind: this.tool, page, at: point, text: "", annotId: null };
      this.press = null;
      this.changed();
      return;
    }
    if (this.tool === "signature") {
      this.signatureSheet = { page, at: point };
      this.press = null;
      this.changed();
    }
  }

  pointerMove(input: PointerInput): void {
    const press = this.press;
    if (!press || !input.pressed || input.page !== press.page) return;
    if (!press.moved && distance(press.at, input.point) < 3) return;
    press.moved = true;
    if (this.tool === "ink" && this.stroke) {
      const last = this.stroke.points[this.stroke.points.length - 1];
      if (!last || Math.hypot(last[0] - input.point.x, last[1] - input.point.y) >= 0.75) {
        this.stroke.points.push([input.point.x, input.point.y]);
        this.changed();
      }
      return;
    }
    if (this.tool === "redact" && this.drag) {
      this.drag = { ...this.drag, to: input.point };
      this.changed();
      return;
    }
    if (press.clickCount <= 1) this.requestSelection(press.page, press.at, input.point, "char");
  }

  pointerUp(input: PointerInput): void {
    const press = this.press;
    this.press = null;
    if (!press) return;
    if (this.tool === "ink" && this.stroke) {
      const stroke = this.stroke;
      this.stroke = null;
      if (press.moved && input.page === stroke.page) stroke.points.push([input.point.x, input.point.y]);
      if (stroke.points.length >= 2) void this.edit("ink", { page: stroke.page, strokes: [stroke.points], color: this.color, width: this.inkWidth }, [stroke.page]);
      this.changed();
      return;
    }
    if (this.tool === "redact" && this.drag) {
      const drag = input.page === this.drag.page ? { ...this.drag, to: input.point } : this.drag;
      this.drag = null;
      const rect = normalizedRect(drag.from, drag.to);
      if (rect.w >= 2 && rect.h >= 2) void this.edit("redact", { page: drag.page, rects: [rect] }, [drag.page]);
      this.changed();
      return;
    }
    if (!press.moved && press.link && this.tool === "select") {
      void this.followLink(press.link);
      return;
    }
    if ((press.moved || press.clickCount >= 2) && (this.tool === "highlight" || this.tool === "underline" || this.tool === "strikeout")) {
      const tool = this.tool;
      void this.flushSelection().then(() => {
        if (this.selection) void this.markSelection(tool);
      });
    }
  }

  private requestSelection(page: number, from: Point, to: Point, granularity: Granularity): void {
    this.selectQueued = { page, from, to, granularity };
    this.kickSelection();
  }

  private kickSelection(): void {
    if (this.selectRunning) return;
    this.selectRunning = this.drainSelection().then(() => {
      this.selectRunning = null;
      if (this.selectQueued) this.kickSelection();
    });
  }

  private async drainSelection(): Promise<void> {
    while (this.selectQueued) {
      const job = this.selectQueued;
      this.selectQueued = null;
      const docId = this.docId;
      if (!docId) return;
      try {
        const result = parseSelection(
          await this.services.engine.request("selectText", {
            docId,
            startPage: job.page,
            endPage: job.page,
            startPt: [job.from.x, job.from.y],
            endPt: [job.to.x, job.to.y],
            granularity: job.granularity,
          }),
          job.page,
        );
        if (docId === this.docId) {
          this.selection = result.text ? { page: job.page, rects: result.rects, text: result.text, markdown: result.markdown, anchor: job.from, focus: job.to } : null;
          this.changed();
        }
      } catch {
        this.selection = null;
        this.changed();
      }
    }
  }

  async flushSelection(): Promise<void> {
    while (this.selectRunning) await this.selectRunning;
  }

  async selectAll(): Promise<void> {
    const size = this.sizes[this.page];
    if (!size) return;
    this.requestSelection(this.page, { x: 0, y: 0 }, { x: size.w, y: size.h }, "char");
    await this.flushSelection();
  }

  clearSelection(): void {
    this.selection = null;
    this.changed();
  }

  async copySelection(markdown: boolean): Promise<boolean> {
    const selection = this.selection;
    if (!selection) return false;
    await this.services.copy(markdown ? selection.markdown || selection.text : selection.text);
    this.showNotice(markdown ? "Copied as Markdown" : "Copied");
    return true;
  }

  async markSelection(kind: MarkupTool): Promise<void> {
    const selection = this.selection;
    if (!selection || !selection.rects.length) return;
    this.selection = null;
    const params: Record<string, unknown> = { page: selection.page, rects: selection.rects, text: selection.text };
    if (kind !== "redact") params.color = kind === "highlight" ? this.color : this.markColor();
    await this.edit(kind, params, [selection.page]);
  }

  private markColor(): string {
    return this.color === HIGHLIGHT_COLORS[0] ? "#e5484d" : this.color;
  }

  private fieldAt(page: number, point: Point): FormField | null {
    for (const field of this.fields) if (field.page === page && !field.readOnly && inside(point, field.rect)) return field;
    return null;
  }

  activateField(field: FormField): void {
    if (field.kind === "checkbox") {
      void this.setField(field.id, field.value ? "Off" : field.onState ?? "On", field.page);
      return;
    }
    if (field.kind === "radio") {
      void this.setField(field.id, field.onState ?? field.options[0] ?? "On", field.page);
      return;
    }
    if (field.kind === "signature") {
      this.signatureSheet = { page: field.page, at: { x: field.rect.x, y: field.rect.y } };
      this.changed();
      return;
    }
    if (field.kind === "button") return;
    this.fieldEdit = { fieldId: field.id, value: field.value };
    this.changed();
  }

  updateFieldEdit(value: string): void {
    if (!this.fieldEdit) return;
    this.fieldEdit = { ...this.fieldEdit, value };
    this.changed();
  }

  async commitFieldEdit(): Promise<void> {
    const edit = this.fieldEdit;
    this.fieldEdit = null;
    this.changed();
    if (!edit) return;
    const field = this.fields.find((entry) => entry.id === edit.fieldId);
    if (field && field.value !== edit.value) await this.setField(field.id, edit.value, field.page);
  }

  cancelFieldEdit(): void {
    this.fieldEdit = null;
    this.changed();
  }

  async setField(id: string, value: string, page: number): Promise<void> {
    const target = this.fields.find((field) => field.id === id);
    const name = target ? target.name : id;
    const shown = target && (target.kind === "checkbox" || target.kind === "radio") && value === "Off" ? "" : value;
    this.fields = this.fields.map((field) => {
      if (field.name !== name) return field;
      if (field.kind === "radio") return { ...field, value: field.id === id ? shown : "" };
      return { ...field, value: shown };
    });
    this.changed();
    await this.edit("setField", { name, value }, [page]);
  }

  async followLink(link: Link): Promise<void> {
    if (link.page !== null) {
      this.goToPage(link.page);
      return;
    }
    if (link.url && /^(?:https?|mailto):/i.test(link.url)) await this.services.openUrl(link.url).catch(() => {});
  }

  updateDraft(text: string): void {
    if (!this.draft) return;
    this.draft = { ...this.draft, text };
    this.changed();
  }

  cancelDraft(): void {
    this.draft = null;
    this.changed();
  }

  async commitDraft(): Promise<void> {
    const draft = this.draft;
    this.draft = null;
    this.changed();
    if (!draft || !draft.text.trim()) return;
    if (draft.annotId) {
      await this.edit("note", { page: draft.page, id: draft.annotId, contents: draft.text }, [draft.page]);
      return;
    }
    if (draft.kind === "note") {
      await this.edit("note", { page: draft.page, at: [draft.at.x, draft.at.y], contents: draft.text, color: this.color }, [draft.page]);
      return;
    }
    const lines = draft.text.split("\n");
    const width = Math.max(48, Math.min(360, Math.max(...lines.map((line) => line.length)) * 6.6 + 12));
    const rect = { x: draft.at.x, y: draft.at.y, w: width, h: lines.length * 15 + 8 };
    await this.edit("freetext", { page: draft.page, rect, text: draft.text, fontSize: 12, color: "#1c1c24" }, [draft.page]);
  }

  editAnnot(annot: Annot): void {
    const rect = annot.rects[0] ?? { x: 0, y: 0, w: 0, h: 0 };
    this.draft = { kind: "note", page: annot.page, at: { x: rect.x, y: rect.y }, text: annot.contents, annotId: annot.id };
    this.goToPage(annot.page);
    this.changed();
  }

  closeSignatureSheet(): void {
    this.signatureSheet = null;
    this.changed();
  }

  async placeSignature(signature: SavedSignature, remember: boolean): Promise<void> {
    const sheet = this.signatureSheet;
    this.signatureSheet = null;
    this.changed();
    if (!sheet) return;
    if (remember) await this.registry.saveSignature(signature);
    const aspect = signature.height > 0 && signature.width > 0 ? signature.height / signature.width : 0.35;
    const field = this.fields.find((entry) => entry.kind === "signature" && entry.page === sheet.page && inside(sheet.at, entry.rect));
    const rect = field ? field.rect : { x: sheet.at.x, y: sheet.at.y, w: SIGNATURE_WIDTH, h: SIGNATURE_WIDTH * aspect };
    const scaleX = rect.w / Math.max(1, signature.width);
    const scaleY = rect.h / Math.max(1, signature.height);
    const strokes = signature.strokes.map((stroke) => stroke.map(([x, y]) => [x * scaleX, y * scaleY]));
    await this.edit("signature", { page: sheet.page, rect, strokes, text: signature.text, color: "#1c1c24" }, [sheet.page]);
    this.tool = "select";
    this.changed();
  }

  async edit(op: string, params: Record<string, unknown>, pages: number[]): Promise<EditResult | null> {
    const docId = this.docId;
    if (!docId) return null;
    try {
      const raw = await this.services.engine.request("edit", { docId, op: { type: op, ...params } });
      if (docId !== this.docId) return null;
      const result = parseEdit(raw, pages);
      this.apply(result);
      if (op !== "setField") void this.loadAnnots();
      return result;
    } catch (error) {
      if (docId === this.docId) {
        if (op === "setField") void this.loadFields();
        this.fail("edit", "Couldn't change the PDF", error, false);
      }
      return null;
    }
  }

  private apply(result: EditResult): void {
    this.dirty = result.dirty;
    this.canUndo = result.canUndo;
    this.canRedo = result.canRedo;
    if (result.pages && this.pagesDiffer(result.pages)) {
      const page = this.page;
      this.sizes = result.pages;
      if (this.info) this.info = { ...this.info, pages: result.pages };
      this.sizesStamp++;
      this.cachedLayout = null;
      this.baseRev++;
      this.clearRenders();
      this.page = Math.min(page, Math.max(0, this.sizes.length - 1));
      if (this.scrollBase !== 0) this.scrollTo(this.scroll);
      void this.loadFields();
      this.schedulePlan();
    } else if (result.changed.length) {
      this.invalidatePages(result.changed);
    }
    if (this.flow) this.flow = null;
    this.changed();
  }

  private pagesDiffer(pages: Size[]): boolean {
    if (pages.length !== this.sizes.length) return true;
    return pages.some((size, index) => Math.abs(size.w - this.sizes[index].w) > 0.01 || Math.abs(size.h - this.sizes[index].h) > 0.01);
  }

  async undo(): Promise<void> {
    await this.history("undo");
  }

  async redo(): Promise<void> {
    await this.history("redo");
  }

  private async history(method: "undo" | "redo"): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    try {
      const raw = await this.services.engine.request(method, { docId });
      if (docId !== this.docId) return;
      this.apply(parseEdit(raw, this.sizes.map((_, index) => index)));
      void this.loadAnnots();
      if (this.fields.length) void this.loadFields();
    } catch (error) {
      this.fail("edit", method === "undo" ? "Couldn't undo" : "Couldn't redo", error, false);
    }
  }

  async deleteAnnot(id: string): Promise<void> {
    const annot = this.annots.find((entry) => entry.id === id);
    if (!annot) return;
    this.annots = this.annots.filter((entry) => entry.id !== id);
    this.changed();
    await this.edit("deleteAnnot", { page: annot.page, index: annot.index }, [annot.page]);
  }

  async rotatePages(pages: number[], degrees: 90 | -90 | 180): Promise<void> {
    await this.edit("rotatePages", { pages, delta: degrees }, pages);
  }

  async deletePages(pages: number[]): Promise<void> {
    if (pages.length >= this.sizes.length) {
      this.problem = { kind: "edit", title: "Couldn't delete pages", message: "A PDF needs at least one page.", retry: false };
      this.changed();
      return;
    }
    await this.edit("deletePages", { pages }, pages);
  }

  async movePage(page: number, direction: 1 | -1): Promise<void> {
    const to = page + direction;
    if (to < 0 || to >= this.sizes.length) return;
    const order = this.sizes.map((_, index) => index);
    order[page] = to;
    order[to] = page;
    const result = await this.edit("reorderPages", { order }, [page, to]);
    if (result) this.goToPage(to);
  }

  async insertBlank(after: number): Promise<void> {
    const size = this.sizes[after] ?? this.sizes[0] ?? { w: 612, h: 792 };
    const result = await this.edit("insertBlank", { afterPage: after, width: size.w, height: size.h }, [after + 1]);
    if (result) this.goToPage(after + 1);
  }

  async setMode(mode: Mode): Promise<void> {
    this.mode = mode;
    this.changed();
    if (mode === "page") {
      this.target = { top: this.scroll.y, left: this.scroll.x, nonce: this.target.nonce + 1 };
      this.schedulePlan();
      return;
    }
    if (this.flow || this.flowLoading) return;
    const docId = this.docId;
    if (!docId) return;
    this.flowLoading = true;
    this.changed();
    try {
      const result = await this.services.engine.request("flow", { docId }, { timeoutMs: 120000 });
      if (docId === this.docId) this.flow = parseFlow(result);
    } catch (error) {
      if (docId === this.docId) {
        this.mode = "page";
        this.fail("edit", "Couldn't make a reading view", error, false);
      }
    } finally {
      this.flowLoading = false;
      this.changed();
    }
  }

  toggleReadMode(): void {
    void this.setMode(this.mode === "read" ? "page" : "read");
  }

  setReadPaper(paper: Paper): void {
    this.readPaper = paper;
    this.registry.savePrefs({ readPaper: paper });
    this.changed();
  }

  stepReadSize(direction: 1 | -1): void {
    const at = READ_SIZES.findIndex((size) => size >= this.readSize);
    const index = Math.min(READ_SIZES.length - 1, Math.max(0, (at < 0 ? READ_SIZES.length - 1 : at) + direction));
    this.readSize = READ_SIZES[index];
    this.registry.savePrefs({ readSize: this.readSize });
    this.changed();
  }

  async save(choose: boolean): Promise<boolean> {
    if (!this.docId || this.busy) return false;
    const local = this.localPath();
    let target = choose ? null : local;
    if (!target) target = await this.services.chooseSavePath(this.name, ["pdf"]);
    if (!target) return false;
    return this.saveTo(target, choose && local !== null && target !== local);
  }

  localPath(): string | null {
    return this.savePath ?? this.sourcePath;
  }

  private async saveTo(target: string, copy = false): Promise<boolean> {
    const docId = this.docId;
    if (!docId || this.busy) return false;
    this.retrySave = null;
    this.busy = "Saving…";
    this.changed();
    try {
      const params: Record<string, unknown> = copy ? { docId, path: target, copy: true } : { docId, path: target };
      const saved = (await this.services.engine.request("save", params, { timeoutMs: 120000 })) as { canUndo?: unknown; canRedo?: unknown } | null;
      if (docId !== this.docId) return true;
      this.busy = null;
      if (copy) {
        this.showNotice(`Saved copy to ${baseName(target)}`);
        return true;
      }
      this.savePath = target;
      this.path = target;
      this.dirty = false;
      this.canUndo = saved?.canUndo === true;
      this.canRedo = saved?.canRedo === true;
      this.showNotice("Saved");
      return true;
    } catch (error) {
      this.retrySave = { path: target, copy };
      this.fail("save", "Couldn't save PDF", error, false);
      return false;
    }
  }

  async print(): Promise<void> {
    const docId = this.docId;
    if (!docId || this.busy) return;
    this.busy = "Preparing to print…";
    this.changed();
    let temporary: string | null = null;
    try {
      let path = this.dirty || !this.path ? null : this.sourcePath ?? this.path;
      if (!path) {
        path = temporary = await this.services.stagingPath(`print-${hashText(docId)}.pdf`);
        await this.services.engine.request("save", { docId, path, copy: true }, { timeoutMs: 120000 });
      }
      await this.services.print(path);
      this.busy = null;
      this.changed();
    } catch (error) {
      this.fail("print", "Couldn't print PDF", error, false);
    } finally {
      this.discard(temporary);
    }
  }

  async exportMarkdown(): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    const target = await this.services.chooseSavePath(this.name.replace(/\.pdf$/i, "") + ".md", ["md"]);
    if (!target) return;
    this.busy = "Exporting…";
    this.changed();
    try {
      await this.services.engine.request("export", { docId, format: "markdown", destPath: target }, { timeoutMs: 300000 });
      this.busy = null;
      this.showNotice("Exported as Markdown");
    } catch (error) {
      this.fail("export", "Couldn't export PDF", error, false);
    }
  }

  async runOcr(page: number): Promise<void> {
    const docId = this.docId;
    if (!docId || this.busy) return;
    this.busy = `Recognizing text on page ${page + 1}…`;
    this.changed();
    try {
      const raw = await this.services.engine.request("ocrPage", { docId, page, embed: true }, { timeoutMs: 300000 });
      if (docId !== this.docId) return;
      this.busy = null;
      this.apply(parseEdit(raw, [page]));
      this.links.delete(page);
      this.showNotice(`Recognized text on page ${page + 1}`);
    } catch (error) {
      this.fail("ocr", "Couldn't recognize text", error, false);
    }
  }

  async saveAttachment(name: string): Promise<void> {
    const docId = this.docId;
    if (!docId) return;
    const target = await this.services.chooseSavePath(name, []);
    if (!target) return;
    try {
      const attachment = this.attachments.find((entry) => entry.name === name);
      await this.services.engine.request("saveAttachment", attachment ? { docId, index: attachment.index, name, destPath: target } : { docId, name, destPath: target });
      this.showNotice(`Saved ${name}`);
    } catch (error) {
      this.fail("attachment", "Couldn't save attachment", error, false);
    }
  }

  escape(): boolean {
    if (this.fieldEdit) this.cancelFieldEdit();
    else if (this.draft) this.cancelDraft();
    else if (this.signatureSheet) this.closeSignatureSheet();
    else if (this.find.open) this.closeFind();
    else if (this.selection) this.clearSelection();
    else if (this.tool !== "select") this.setTool("select");
    else if (this.problem && this.status === "ready") this.dismissProblem();
    else if (this.mode === "read") void this.setMode("page");
    else return false;
    return true;
  }

  async run(command: string): Promise<boolean> {
    switch (command) {
      case "pdf-viewer.find":
        this.openFind();
        return true;
      case "pdf-viewer.toggleSidebar":
        this.toggleSidebar();
        return true;
      case "pdf-viewer.toggleReadMode":
        this.toggleReadMode();
        return true;
      case "pdf-viewer.save":
        await this.save(false);
        return true;
      case "pdf-viewer.print":
        await this.print();
        return true;
      case "pdf-viewer.zoomIn":
        this.zoomStep(1);
        return true;
      case "pdf-viewer.zoomOut":
        this.zoomStep(-1);
        return true;
      case "pdf-viewer.fitWidth":
        this.setZoomMode("fitWidth");
        return true;
      case "pdf-viewer.fitPage":
        this.setZoomMode("fitPage");
        return true;
      case "pdf-viewer.runOcr":
        await this.runOcr(this.page);
        return true;
      default:
        return false;
    }
  }

  visibleRange(): [number, number] {
    if (!this.sizes.length || this.viewport.height <= 0) return [0, Math.min(this.sizes.length, 3)];
    const layout = this.layout();
    return range(layout, this.scroll.y - this.viewport.height * 0.5, this.scroll.y + this.viewport.height * 1.5);
  }
}

function baseName(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/");
  return parts[parts.length - 1] || path;
}

function friendly(error: unknown): string {
  if (error instanceof RpcError) return error.message;
  const text = messageOf(error);
  return text.length > 240 ? `${text.slice(0, 239)}…` : text;
}

export function buildSignature(id: string, strokes: Array<Array<[number, number]>>, text: string | null): SavedSignature | null {
  const name = (text ?? "").trim();
  const drawn = strokes.filter((stroke) => stroke.length > 1);
  if (!drawn.length) {
    if (!name) return null;
    return { id, name, strokes: [], text: name, width: Math.max(80, name.length * 14), height: 36 };
  }
  let x0 = Infinity;
  let y0 = Infinity;
  let x1 = -Infinity;
  let y1 = -Infinity;
  for (const stroke of drawn) {
    for (const [x, y] of stroke) {
      x0 = Math.min(x0, x);
      y0 = Math.min(y0, y);
      x1 = Math.max(x1, x);
      y1 = Math.max(y1, y);
    }
  }
  const pad = 2;
  const moved = drawn.map((stroke) => stroke.map(([x, y]) => [x - x0 + pad, y - y0 + pad] as [number, number]));
  return { id, name: name || "Signature", strokes: moved, text: null, width: Math.max(1, x1 - x0) + pad * 2, height: Math.max(1, y1 - y0) + pad * 2 };
}

const PREFS_KEY = "prefs";
const SIGNATURES_KEY = "signatures";

export function mergePrefs(stored: unknown): Prefs {
  const raw = stored && typeof stored === "object" ? (stored as Partial<Prefs>) : {};
  const papers: Paper[] = ["light", "sepia", "dark"];
  const rows: RowSetting[] = [1, 2, 4, 8, "auto"];
  const modes: ZoomMode[] = ["auto", "fitWidth", "fitPage"];
  return {
    paper: papers.includes(raw.paper as Paper) ? (raw.paper as Paper) : DEFAULT_PREFS.paper,
    perRow: rows.includes(raw.perRow as RowSetting) ? (raw.perRow as RowSetting) : DEFAULT_PREFS.perRow,
    zoomMode: modes.includes(raw.zoomMode as ZoomMode) ? (raw.zoomMode as ZoomMode) : DEFAULT_PREFS.zoomMode,
    readPaper: papers.includes(raw.readPaper as Paper) ? (raw.readPaper as Paper) : DEFAULT_PREFS.readPaper,
    readSize: READ_SIZES.includes(raw.readSize as number) ? (raw.readSize as number) : DEFAULT_PREFS.readSize,
    color: typeof raw.color === "string" && /^#[0-9a-f]{6}$/i.test(raw.color) ? raw.color : DEFAULT_PREFS.color,
    sidebarOpen: typeof raw.sidebarOpen === "boolean" ? raw.sidebarOpen : DEFAULT_PREFS.sidebarOpen,
    cover: typeof raw.cover === "boolean" ? raw.cover : DEFAULT_PREFS.cover,
    r2l: typeof raw.r2l === "boolean" ? raw.r2l : DEFAULT_PREFS.r2l,
  };
}

export function mergeSignatures(stored: unknown): SavedSignature[] {
  if (!Array.isArray(stored)) return [];
  return stored
    .filter((entry): entry is SavedSignature => !!entry && typeof entry === "object" && typeof (entry as SavedSignature).id === "string")
    .map((entry) => ({
      id: entry.id,
      name: typeof entry.name === "string" ? entry.name : "Signature",
      strokes: Array.isArray(entry.strokes) ? entry.strokes : [],
      text: typeof entry.text === "string" ? entry.text : null,
      width: typeof entry.width === "number" ? entry.width : 320,
      height: typeof entry.height === "number" ? entry.height : 120,
    }))
    .slice(0, 12);
}

export class Registry {
  readonly services: Services;
  readonly docs = new Map<string, DocumentStore>();
  private readonly byDoc = new Map<string, DocumentStore>();
  prefs: Prefs = { ...DEFAULT_PREFS };
  signatures: SavedSignature[] = [];
  activeTabId: string | null = null;
  private prefsLoaded: Promise<void> | null = null;
  private readonly listeners = new Set<() => void>();

  constructor(services: Services) {
    this.services = services;
    services.engine.onTile((event) => this.byDoc.get(event.docId)?.takeTile(event));
    services.engine.onFind((event) => this.byDoc.get(event.docId)?.takeFind(event));
    services.engine.onRestart(() => {
      this.byDoc.clear();
      for (const doc of this.docs.values()) void doc.reopen();
    });
  }

  loadPrefs(): Promise<void> {
    if (!this.prefsLoaded) {
      this.prefsLoaded = (async () => {
        const [prefs, signatures] = await Promise.all([
          this.services.readPref(PREFS_KEY).catch(() => null),
          this.services.readPref(SIGNATURES_KEY).catch(() => null),
        ]);
        this.prefs = mergePrefs(prefs);
        this.signatures = mergeSignatures(signatures);
        this.emit();
      })();
    }
    return this.prefsLoaded;
  }

  savePrefs(patch: Partial<Prefs>): void {
    this.prefs = mergePrefs({ ...this.prefs, ...patch });
    void this.services.writePref(PREFS_KEY, this.prefs).catch(() => {});
  }

  async saveSignature(signature: SavedSignature): Promise<void> {
    this.signatures = [signature, ...this.signatures.filter((entry) => entry.id !== signature.id)].slice(0, 12);
    this.emit();
    await this.services.writePref(SIGNATURES_KEY, this.signatures).catch(() => {});
  }

  async removeSignature(id: string): Promise<void> {
    this.signatures = this.signatures.filter((entry) => entry.id !== id);
    this.emit();
    await this.services.writePref(SIGNATURES_KEY, this.signatures).catch(() => {});
  }

  onChange(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private emit(): void {
    for (const listener of [...this.listeners]) listener();
    for (const doc of this.docs.values()) doc.changed();
  }

  get(tabId: string): DocumentStore | null {
    return this.docs.get(tabId) ?? null;
  }

  open(tabId: string, url: string): DocumentStore {
    let doc = this.docs.get(tabId);
    if (!doc) {
      doc = new DocumentStore(tabId, this);
      this.docs.set(tabId, doc);
    } else if (documentKey(doc.url) === documentKey(url) && doc.status !== "error" && doc.status !== "idle") {
      return doc;
    }
    void doc.load(url);
    return doc;
  }

  async close(tabId: string): Promise<void> {
    const doc = this.docs.get(tabId);
    if (!doc) return;
    this.docs.delete(tabId);
    await doc.dispose();
  }

  route(docId: string, doc: DocumentStore): void {
    this.byDoc.set(docId, doc);
  }

  unroute(docId: string): void {
    this.byDoc.delete(docId);
  }

  routed(docId: string): DocumentStore | null {
    return this.byDoc.get(docId) ?? null;
  }

  async run(tabId: string | null, command: string): Promise<boolean> {
    const doc = tabId ? this.docs.get(tabId) : null;
    if (!doc) return false;
    return doc.run(command);
  }
}

export function sharedRegistry(create: () => Registry): Registry {
  const holder = globalThis as unknown as { __darklinePdf?: Registry };
  if (!holder.__darklinePdf) holder.__darklinePdf = create();
  return holder.__darklinePdf;
}
