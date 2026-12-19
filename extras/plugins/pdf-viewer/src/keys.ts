import type { Tool } from "./types.ts";

export type Modifiers = { shift: boolean; control: boolean; alt: boolean; platform: boolean };
export type KeyEvent = { key: string; keyChar?: string | null; modifiers: Modifiers };

export type KeyAction =
  | "find"
  | "findNext"
  | "findPrevious"
  | "zoomIn"
  | "zoomOut"
  | "fitWidth"
  | "fitPage"
  | "save"
  | "saveAs"
  | "print"
  | "undo"
  | "redo"
  | "copy"
  | "copyMarkdown"
  | "selectAll"
  | "escape"
  | "nextPage"
  | "previousPage"
  | "screenDown"
  | "screenUp"
  | "firstPage"
  | "lastPage"
  | "toggleSidebar"
  | "toggleReadMode"
  | "deleteSelection"
  | { tool: Tool };

export type KeyContext = { typing: boolean; mac: boolean };

const KEY_ALIASES: Record<string, string> = {
  arrowleft: "left",
  arrowright: "right",
  arrowup: "up",
  arrowdown: "down",
  esc: "escape",
  " ": "space",
  spacebar: "space",
  plus: "=",
  "+": "=",
  minus: "-",
  equal: "=",
  page_up: "pageup",
  page_down: "pagedown",
  del: "delete",
};

const TOOL_KEYS: Record<string, Tool> = {
  v: "select",
  h: "highlight",
  u: "underline",
  k: "strikeout",
  n: "note",
  d: "ink",
  t: "text",
  g: "signature",
  r: "redact",
};

export function normalizeKey(key: string): string {
  const lower = key.toLowerCase();
  return KEY_ALIASES[lower] ?? lower;
}

export function keyAction(event: KeyEvent, context: KeyContext): KeyAction | null {
  const key = normalizeKey(event.key);
  const m = event.modifiers;
  const mod = context.mac ? m.platform : m.control;
  if (key === "escape") return "escape";
  if (mod && !m.alt) {
    if (key === "f") return "find";
    if (key === "g") return m.shift ? "findPrevious" : "findNext";
    if (key === "=") return "zoomIn";
    if (key === "-") return "zoomOut";
    if (key === "0") return m.shift ? "fitPage" : "fitWidth";
    if (key === "9") return "fitPage";
    if (key === "s") return m.shift ? "saveAs" : "save";
    if (key === "p") return "print";
    if (key === "z") return m.shift ? "redo" : "undo";
    if (key === "y" && !context.mac) return "redo";
    if (key === "c" && !context.typing) return "copy";
    if (key === "a" && !context.typing) return "selectAll";
    if (key === "up" || key === "home") return "firstPage";
    if (key === "down" || key === "end") return "lastPage";
    return null;
  }
  if (mod && m.alt) {
    if (key === "c") return "copyMarkdown";
    if (key === "s") return "toggleSidebar";
    if (key === "r") return "toggleReadMode";
    return null;
  }
  if (context.typing || m.control || m.platform) return null;
  if (key === "right") return "nextPage";
  if (key === "left") return "previousPage";
  if (key === "pagedown") return "screenDown";
  if (key === "pageup") return "screenUp";
  if (key === "space") return m.shift ? "screenUp" : "screenDown";
  if (key === "home") return "firstPage";
  if (key === "end") return "lastPage";
  if (key === "backspace" || key === "delete") return "deleteSelection";
  if (!m.alt && !m.shift && Object.prototype.hasOwnProperty.call(TOOL_KEYS, key)) return { tool: TOOL_KEYS[key] };
  return null;
}

export const MASK = "•";

export function maskEdit(secret: string, next: string): string {
  let kept = 0;
  while (kept < next.length && next[kept] === MASK) kept++;
  return secret.slice(0, Math.min(kept, secret.length)) + next.slice(kept);
}

export function masked(secret: string): string {
  return MASK.repeat(secret.length);
}

export function parsePageInput(value: string, count: number): number | null {
  const trimmed = value.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const page = Number(trimmed);
  if (page < 1 || page > count) return null;
  return page - 1;
}
