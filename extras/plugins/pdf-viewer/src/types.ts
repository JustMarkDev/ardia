import type { FindMatch, FindProgress, TileEvent } from "./client.ts";
import type { Point, Rect, Size } from "./layout.ts";

export type Tool = "select" | "highlight" | "underline" | "strikeout" | "note" | "ink" | "text" | "signature" | "redact";
export type MarkupTool = "highlight" | "underline" | "strikeout" | "squiggly" | "redact";
export type Paper = "light" | "sepia" | "dark";
export type Mode = "page" | "read";
export type ZoomMode = "auto" | "fitWidth" | "fitPage" | "custom";
export type RowSetting = 1 | 2 | 4 | 8 | "auto";
export type SidebarTab = "pages" | "outline" | "notes" | "layers" | "info";
export type Status = "idle" | "loading" | "password" | "ready" | "error";
export type Granularity = "char" | "word" | "line";
export type ErrorKind = "open" | "save" | "print" | "export" | "edit" | "ocr" | "find" | "attachment";

export type DocInfo = {
  docId: string;
  pages: Size[];
  title: string | null;
  author: string | null;
  subject: string | null;
  producer: string | null;
  encrypted: boolean;
  hasOutline: boolean;
  hasLayers: boolean;
  hasForms: boolean;
  attachments: number;
};

export type OutlineItem = { id: string; title: string; page: number | null; url: string | null; children: OutlineItem[] };
export type Annot = { id: string; index: number; kind: string; page: number; rects: Rect[]; color: string; contents: string; author: string | null; modified: string | null };
export type Layer = { id: string; name: string; visible: boolean };
export type FieldKind = "text" | "checkbox" | "radio" | "choice" | "signature" | "button";
export type FormField = { id: string; page: number; rect: Rect; kind: FieldKind; name: string; value: string; options: string[]; readOnly: boolean; onState: string | null };
export type Attachment = { index: number; name: string; size: number; description: string | null };
export type Link = { rect: Rect; page: number | null; url: string | null; point: Point | null };
export type FlowBlock = { kind: string; text: string; level: number; page: number };
export type Selection = { page: number; rects: Rect[]; text: string; markdown: string; anchor: Point; focus: Point };
export type Stroke = { page: number; points: Array<[number, number]> };
export type Draft = { kind: "note" | "text"; page: number; at: Point; text: string; annotId: string | null };
export type SignatureSheet = { page: number; at: Point };
export type SavedSignature = { id: string; name: string; strokes: Array<Array<[number, number]>>; text: string | null; width: number; height: number };
export type FieldEdit = { fieldId: string; value: string };
export type Problem = { kind: ErrorKind; title: string; message: string; retry: boolean };
export type Notice = { text: string; at: number };
export type Tile = TileEvent & { at: number };
export type Thumb = { path: string | null; solid: string | null; w: number; h: number };

export type FindState = {
  open: boolean;
  query: string;
  caseSensitive: boolean;
  wholeWord: boolean;
  regex: boolean;
  searchId: number | string | null;
  matches: FindMatch[];
  active: number;
  scanned: number;
  total: number;
  done: boolean;
  focusNonce: number;
};

export type Viewport = { width: number; height: number; scale: number };
export type ScrollTarget = { top: number; left: number; nonce: number };

export type Prefs = {
  paper: Paper;
  perRow: RowSetting;
  zoomMode: ZoomMode;
  readPaper: Paper;
  readSize: number;
  color: string;
  sidebarOpen: boolean;
  cover: boolean;
  r2l: boolean;
};

export type EditResult = {
  changed: number[];
  pages: Size[] | null;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  annotId: string | null;
};

export type { FindMatch, FindProgress, Point, Rect, Size, TileEvent };
