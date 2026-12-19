import { fileUrlOf } from "./detect.ts";
import type { FindState, Paper, Rect, Tool } from "./types.ts";

export const PAPER: Record<Paper, { desk: string; page: string; ink: string; edge: string; label: string }> = {
  light: { desk: "#f1f2f6", page: "#ffffff", ink: "#1c1c1e", edge: "#00000012", label: "Paper" },
  sepia: { desk: "#e8dfd0", page: "#f4ecd8", ink: "#433422", edge: "#43342218", label: "Sepia" },
  dark: { desk: "#131417", page: "#1a1b1e", ink: "#e4e4e7", edge: "#ffffff12", label: "Dark" },
};

export const READ_PAPER: Record<Paper, { ground: string; ink: string; soft: string }> = {
  light: { ground: "#fbfbf8", ink: "#1c1c1e", soft: "#6b6b73" },
  sepia: { ground: "#f4ecd8", ink: "#433422", soft: "#8a7558" },
  dark: { ground: "#161618", ink: "#e6e6e8", soft: "#8e8e96" },
};

export const TOOLS: Array<{ tool: Tool; icon: string; label: string; key: string }> = [
  { tool: "select", icon: "cursorarrow", label: "Select", key: "V" },
  { tool: "highlight", icon: "highlighter", label: "Highlight", key: "H" },
  { tool: "underline", icon: "underline", label: "Underline", key: "U" },
  { tool: "note", icon: "note.text", label: "Note", key: "N" },
  { tool: "ink", icon: "scribble", label: "Draw", key: "D" },
  { tool: "text", icon: "character.textbox", label: "Text", key: "T" },
  { tool: "signature", icon: "signature", label: "Sign", key: "G" },
  { tool: "redact", icon: "eye.slash", label: "Redact", key: "R" },
];

export const SELECTION_FILL = "#2f6fed47";
export const MATCH_FILL = "#ffd4006b";
export const ACTIVE_MATCH_FILL = "#ff9f0ab0";
export const ACTIVE_MATCH_EDGE = "#ff9f0a";
export const FIELD_FILL = "#2f6fed14";
export const FIELD_EDGE = "#2f6fed80";
export const REDACT_FILL = "#00000052";
export const REDACT_EDGE = "#000000";

export const ITEM = "flex flex-row items-center justify-center h-8 rounded-full cursor-pointer";
export const ICON_ITEM = `${ITEM} w-8`;
export const ITEM_IDLE = "hover:bg-surface-hover";
export const ITEM_ACTIVE = "bg-accent/15";
export const DIVIDER = "w-px h-4 bg-border mx-1 shrink-0";
export const ROW = "flex flex-row items-center gap-2 h-8 px-2 rounded-lg cursor-pointer hover:bg-surface-hover";
export const PRIMARY = "flex flex-row items-center justify-center h-8 px-4 rounded-full bg-accent text-accent-foreground text-sm font-medium cursor-pointer";
export const SECONDARY = "flex flex-row items-center justify-center h-8 px-4 rounded-full bg-surface-hover text-foreground text-sm cursor-pointer";

export function px(value: number): string {
  if (!Number.isFinite(value)) return "0px";
  return `${Math.round(value * 100) / 100}px`;
}

export function box(rect: Rect): string {
  return `absolute left-[${px(rect.x)}] top-[${px(rect.y)}] w-[${px(rect.w)}] h-[${px(rect.h)}]`;
}

export function imageSrc(path: string): string {
  return /^(?:file|data|https?):/i.test(path) ? path : fileUrlOf(path);
}

export function percent(zoom: number): string {
  return `${Math.round(zoom * 100)}%`;
}

export function bytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${Math.round(size / 102.4) / 10} KB`;
  return `${Math.round(size / 104857.6) / 10} MB`;
}

export function middleTruncate(text: string, max: number): string {
  if (text.length <= max) return text;
  const keep = Math.max(2, max - 1);
  const head = Math.ceil(keep / 2);
  return `${text.slice(0, head)}…${text.slice(text.length - (keep - head))}`;
}

export function kindLabel(kind: string): string {
  const labels: Record<string, string> = {
    highlight: "Highlight",
    underline: "Underline",
    strikeout: "Strikethrough",
    squiggly: "Squiggly",
    note: "Note",
    text: "Note",
    freetext: "Text",
    ink: "Drawing",
    shape: "Shape",
    square: "Shape",
    circle: "Shape",
    redact: "Redaction",
    signature: "Signature",
    stamp: "Stamp",
  };
  return Object.prototype.hasOwnProperty.call(labels, kind) ? labels[kind] : "Annotation";
}

export function pointsToSize(w: number, h: number): string {
  const inches = (value: number) => Math.round((value / 72) * 100) / 100;
  if (Math.abs(w - 612) < 2 && Math.abs(h - 792) < 2) return "US Letter";
  if (Math.abs(w - 595) < 2 && Math.abs(h - 842) < 2) return "A4";
  return `${inches(w)} × ${inches(h)} in`;
}

export function countLabel(find: FindState): string {
  if (!find.query.trim()) return "";
  const total = find.matches.length;
  if (!total) return find.done ? "No matches" : "Searching…";
  const at = find.active >= 0 ? find.active + 1 : 0;
  return `${at} / ${total}${find.done ? "" : "+"}`;
}
