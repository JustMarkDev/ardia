import type { Annot, Attachment, DocInfo, EditResult, FieldKind, FindMatch, FlowBlock, FormField, Layer, Link, OutlineItem, Paper, Point, Rect, Size, Thumb } from "./types.ts";

type Bag = Record<string, unknown>;

const bag = (value: unknown): Bag => (value && typeof value === "object" && !Array.isArray(value) ? (value as Bag) : {});
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown, fallback = ""): string => (typeof value === "string" ? value : fallback);
const maybeText = (value: unknown): string | null => (typeof value === "string" && value ? value : null);
const num = (value: unknown, fallback = 0): number => (typeof value === "number" && Number.isFinite(value) ? value : fallback);
const maybeNum = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) ? value : null);
const flag = (value: unknown): boolean => value === true;

export function parseSize(value: unknown): Size {
  if (Array.isArray(value)) return { w: Math.max(1, num(value[0], 612)), h: Math.max(1, num(value[1], 792)) };
  const raw = bag(value);
  return { w: Math.max(1, num(raw.w ?? raw.width, 612)), h: Math.max(1, num(raw.h ?? raw.height, 792)) };
}

export function parseRect(value: unknown): Rect {
  if (Array.isArray(value)) return { x: num(value[0]), y: num(value[1]), w: Math.max(0, num(value[2])), h: Math.max(0, num(value[3])) };
  const raw = bag(value);
  return { x: num(raw.x), y: num(raw.y), w: Math.max(0, num(raw.w ?? raw.width)), h: Math.max(0, num(raw.h ?? raw.height)) };
}

export function parsePoint(value: unknown): Point | null {
  if (Array.isArray(value)) return { x: num(value[0]), y: num(value[1]) };
  const raw = bag(value);
  if (typeof raw.x !== "number" || typeof raw.y !== "number") return null;
  return { x: raw.x, y: raw.y };
}

export function engineTheme(paper: Paper): string {
  return paper === "light" ? "paper" : paper;
}

export function sameTheme(engine: unknown, paper: Paper): boolean {
  return engine === paper || engine === engineTheme(paper);
}

const channel = (value: unknown): number => {
  const n = num(value);
  return Math.round(Math.max(0, Math.min(1, n > 1 ? n / 255 : n)) * 255);
};

export function parseColor(value: unknown, fallback = "#ffd400"): string {
  if (typeof value === "string" && /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(value.trim())) return value.trim().toLowerCase();
  if (Array.isArray(value) && value.length >= 3 && value.slice(0, 3).every((part) => typeof part === "number" && Number.isFinite(part))) {
    return `#${value
      .slice(0, 3)
      .map((part) => channel(part).toString(16).padStart(2, "0"))
      .join("")}`;
  }
  return fallback;
}

export function parseInfo(value: unknown): DocInfo {
  const raw = bag(value);
  const meta = bag(raw.metadata ?? raw.info);
  const pages = list(raw.pages ?? raw.sizes).map(parseSize);
  const count = num(raw.pageCount, pages.length);
  while (pages.length < count) pages.push(pages[pages.length - 1] ?? { w: 612, h: 792 });
  return {
    docId: String(raw.docId ?? raw.id ?? ""),
    pages,
    title: maybeText(raw.title ?? meta.title),
    author: maybeText(raw.author ?? meta.author),
    subject: maybeText(raw.subject ?? meta.subject),
    producer: maybeText(raw.producer ?? meta.producer),
    encrypted: flag(raw.encrypted),
    hasOutline: flag(raw.hasOutline ?? raw.outline),
    hasLayers: flag(raw.hasLayers ?? raw.layers),
    hasForms: flag(raw.hasForms ?? raw.hasForm ?? raw.forms),
    attachments: Array.isArray(raw.attachments) ? raw.attachments.length : num(raw.attachments, 0),
  };
}

export function parseOutline(value: unknown, path = "o"): OutlineItem[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.items ?? raw.outline);
  return items.map((item, index) => {
    const entry = bag(item);
    const id = `${path}.${index}`;
    return {
      id,
      title: text(entry.title, "Untitled").trim() || "Untitled",
      page: maybeNum(entry.page),
      url: maybeText(entry.url),
      children: parseOutline(list(entry.children), id),
    };
  });
}

const ANNOT_KINDS: Record<string, string> = { text: "note", strikeout: "strikeout", freetext: "freetext", square: "square", circle: "circle" };

export function parseAnnots(value: unknown): Annot[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.annots);
  return items.map((item, position) => {
    const entry = bag(item);
    const page = num(entry.page);
    const index = num(entry.index, position);
    const rects = list(entry.lines ?? entry.rects).map(parseRect);
    if (!rects.length && entry.rect) rects.push(parseRect(entry.rect));
    const kind = text(entry.kind ?? entry.subtype ?? entry.type, "note").toLowerCase();
    return {
      id: String(entry.id ?? `${page}:${index}`),
      index,
      kind: ANNOT_KINDS[kind] ?? kind,
      page,
      rects,
      color: parseColor(entry.color),
      contents: text(entry.contents ?? entry.text),
      author: maybeText(entry.author),
      modified: maybeText(entry.modified),
    };
  });
}

export function parseLayers(value: unknown): Layer[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.layers);
  return items.map((item, index) => {
    const entry = bag(item);
    return { id: String(entry.id ?? index), name: text(entry.name, `Layer ${index + 1}`), visible: entry.visible !== false };
  });
}

const FIELD_KINDS = new Set<FieldKind>(["text", "checkbox", "radio", "choice", "signature", "button"]);
const FIELD_ALIASES: Record<string, FieldKind> = { combo: "choice", list: "choice", check: "checkbox" };

export function parseFields(value: unknown): FormField[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.fields ?? raw.forms);
  return items.map((item, index) => {
    const entry = bag(item);
    const named = text(entry.kind ?? entry.type, "text").toLowerCase();
    const kind = FIELD_ALIASES[named] ?? (FIELD_KINDS.has(named as FieldKind) ? (named as FieldKind) : "text");
    const name = text(entry.name);
    const onState = maybeText(entry.onState);
    const rawValue = typeof entry.value === "boolean" ? (entry.value ? onState ?? "On" : "") : text(entry.value);
    const toggles = kind === "checkbox" || kind === "radio";
    const value = toggles ? (rawValue === "Off" || (kind === "radio" && onState !== null && rawValue !== onState) ? "" : rawValue) : rawValue;
    return {
      id: String(entry.id ?? `${name}#${index}`),
      page: num(entry.page),
      rect: parseRect(entry.rect),
      kind,
      name,
      value,
      options: list(entry.options).map((option) => text(option)),
      readOnly: flag(entry.readOnly),
      onState,
    };
  });
}

export function parseAttachments(value: unknown): Attachment[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.attachments);
  return items.map((item, position) => {
    const entry = bag(item);
    return { index: num(entry.index, position), name: text(entry.name, "attachment"), size: num(entry.size), description: maybeText(entry.description) };
  });
}

export function parseLinks(value: unknown): Link[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.links);
  return items.map((item) => {
    const entry = bag(item);
    return { rect: parseRect(entry.rect), page: maybeNum(entry.page), url: maybeText(entry.url ?? entry.uri), point: parsePoint(entry.point ?? entry.dest) };
  });
}

export function parseFlow(value: unknown): FlowBlock[] {
  const raw = bag(value);
  const items = Array.isArray(value) ? value : list(raw.blocks);
  return items
    .map((item) => {
      const entry = bag(item);
      const kind = text(entry.kind ?? entry.type, "paragraph");
      if (kind === "title") return { kind: "heading", text: text(entry.text), level: 1, page: num(entry.page) };
      return { kind: kind === "orderedList" ? "list" : kind, text: text(entry.text), level: num(entry.level, 0), page: num(entry.page) };
    })
    .filter((block) => block.text.trim() || block.kind === "image");
}

export function parseEdit(value: unknown, fallbackPages: number[] = []): EditResult {
  const raw = bag(value);
  const status = bag(raw.status);
  const field = (key: string): unknown => (raw[key] === undefined ? status[key] : raw[key]);
  const sizes = field("pages");
  const pages = Array.isArray(sizes) ? sizes.map(parseSize) : null;
  const reported = raw.changed ?? raw.changedPages;
  const changed = Array.isArray(reported) ? reported.filter((page): page is number => typeof page === "number") : fallbackPages;
  const annotId = field("annotId");
  return {
    changed,
    pages,
    dirty: field("dirty") === undefined ? true : flag(field("dirty")),
    canUndo: field("canUndo") === undefined ? true : flag(field("canUndo")),
    canRedo: flag(field("canRedo")),
    annotId: annotId === undefined || annotId === null ? null : String(annotId),
  };
}

export function parseSelection(value: unknown, page = 0): { text: string; markdown: string; rects: Rect[] } {
  const raw = bag(value);
  const body = text(raw.text);
  const byPage = bag(raw.rectsByPage);
  const rects = Array.isArray(raw.rects) ? raw.rects : list(byPage[String(page)]);
  return { text: body, markdown: text(raw.markdown, body), rects: rects.map(parseRect) };
}

export function parseFindMatches(value: unknown): FindMatch[] {
  return list(value).map((item, position) => {
    const entry = bag(item);
    return { page: num(entry.page), index: num(entry.index, position), snippet: text(entry.snippet), rects: list(entry.rects).map(parseRect) };
  });
}

export function parseThumb(value: unknown): Thumb | null {
  const raw = bag(value);
  const path = maybeText(raw.path);
  const solid = maybeText(raw.solid);
  if (!path && !solid) return null;
  return { path, solid, w: num(raw.w), h: num(raw.h) };
}

export function flowToMarkdown(blocks: FlowBlock[]): string {
  const out: string[] = [];
  for (const block of blocks) {
    const body = block.text.trim();
    if (block.kind === "heading") out.push(`${"#".repeat(Math.min(6, Math.max(1, block.level || 1)))} ${body}`);
    else if (block.kind === "list") out.push(body.split("\n").map((line) => `- ${line.replace(/^[-•*]\s*/, "")}`).join("\n"));
    else if (block.kind === "quote") out.push(body.split("\n").map((line) => `> ${line}`).join("\n"));
    else if (block.kind === "code") out.push(`\`\`\`\n${body}\n\`\`\``);
    else if (body) out.push(body);
  }
  return out.join("\n\n");
}
