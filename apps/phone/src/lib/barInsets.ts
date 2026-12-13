export const DISPLAY_CORNER_RADII: Readonly<Record<string, number>> = {
  "375x667": 0,
  "375x812": 39,
  "360x780": 44,
  "414x896": 39,
  "390x844": 47.33,
  "428x926": 53.33,
  "393x852": 55,
  "430x932": 55,
  "402x874": 62,
  "420x912": 62,
  "440x956": 62,
};

export const SQUARE_BAR_INSET = 16;

export const BAR_CONTROL_GAP = 8;

export const ROUNDED_PHONE_BAR = { side: 20, bottom: 15 } as const;

export type BarInsets = { edge: number; bottom: number; gap: number; displayCorner: number | null };

export function displayCornerRadius(width: number, height: number): number | null {
  const key = `${Math.round(Math.min(width, height))}x${Math.round(Math.max(width, height))}`;
  return DISPLAY_CORNER_RADII[key] ?? null;
}

export const isConcentricCorner = (displayCorner: number | null, control: number): displayCorner is number => displayCorner !== null && displayCorner - control / 2 >= SQUARE_BAR_INSET;

export function barInsetsFor(width: number, height: number, control: number): BarInsets {
  const displayCorner = displayCornerRadius(width, height);
  if (!isConcentricCorner(displayCorner, control)) return { edge: SQUARE_BAR_INSET, bottom: SQUARE_BAR_INSET, gap: SQUARE_BAR_INSET, displayCorner };
  return { edge: ROUNDED_PHONE_BAR.side, bottom: ROUNDED_PHONE_BAR.bottom, gap: BAR_CONTROL_GAP, displayCorner };
}

export const concentricControlRadius = (displayCorner: number, edgeInset: number) => Math.max(0, displayCorner - edgeInset);
