import { HOST_PILL_HEIGHT, materialBarPill, materialBottomBar } from "./barPillLayout.ts";
import { collapsedBarDrop, collapsedPillCenter } from "./deckGeometry.ts";
import type { Design } from "./design.ts";

export type ScrollDirection = "up" | "down";

export type BarCollapse = { tabId: string | null; page: string | null; direction: ScrollDirection; hidden: boolean };

export const BAR_SHOWN: BarCollapse = { tabId: null, page: null, direction: "up", hidden: false };

export const bottomBarCollapses = (design: Design, preference: boolean | null): boolean => preference ?? design !== "original";

export function followScroll(state: BarCollapse, tabId: string | null, page: string | null, direction: ScrollDirection, collapses: boolean): BarCollapse {
  if (!collapses || tabId !== state.tabId || page !== state.page) {
    const unchanged = state.tabId === tabId && state.page === page && state.direction === direction && !state.hidden;
    return unchanged ? state : { tabId, page, direction, hidden: false };
  }
  if (direction === state.direction) return state;
  return { tabId, page, direction, hidden: direction === "down" };
}

export const barShown = (state: BarCollapse): BarCollapse => (state.hidden ? { ...state, hidden: false } : state);

export type PageInsets = { pageBottom: number; toneBottom: number };

export function pageInsets(collapses: boolean, barHeight: number, overlap: number): PageInsets {
  return collapses ? { pageBottom: 0, toneBottom: barHeight } : { pageBottom: barHeight - overlap, toneBottom: overlap };
}

export function collapsedPillBottom(navigationInset: number, design: Design, os: string): number {
  if (design === "material") return navigationInset + materialBottomBar.inset + materialBarPill.height;
  if (design === "redesigned") return collapsedPillCenter(navigationInset, os, HOST_PILL_HEIGHT) + HOST_PILL_HEIGHT / 2;
  return HOST_PILL_HEIGHT;
}

export const collapsedControlsDrop = (navigationInset: number, design: Design, os: string) => (design === "redesigned" ? collapsedBarDrop(navigationInset, os) : 0);

export function foldDropShift(progress: number, drop: number, steps: boolean): number {
  "worklet";
  const folded = Math.min(Math.max(progress, 0), 1);
  return drop * (steps ? (folded >= 0.5 ? 1 : 0) : folded);
}

export type BarCover = { insetsScroll: boolean; bar: number; pill: number; collapses: boolean; cleared: boolean };

export const obscuredBottom = ({ insetsScroll, bar, pill, collapses, cleared }: BarCover) => (insetsScroll ? bar : cleared ? 0 : collapses ? pill : bar);

export type FitRoom = { bar: number; cleared: boolean; underBar: boolean; collapses: boolean; overlap: number };

export function fittedBottom({ bar, cleared, underBar, collapses, overlap }: FitRoom): number {
  if (cleared) return 0;
  if (underBar) return Math.max(bar, 0);
  return collapses ? Math.max(bar - overlap, 0) : 0;
}
