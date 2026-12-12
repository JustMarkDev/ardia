export const listRowLayout = {
  icon: 20,
  iconScaleCap: 2,
  symbolShare: 0.8,
  gap: 12,
  lineGap: 2,
  titleLines: 1,
  largeTextTitleLines: 3,
  largeTextScale: 1.35,
  narrowTitleWidth: 240,
  narrowTitleLines: 2,
  subtitleLines: 1,
  failedReasonLines: 3,
} as const;

export const listSheetInsets = {
  archive: { top: 5, bottom: 5, leading: 14, trailing: 14 },
} as const;

export const libraryLayout = {
  page: 16,
  tight: 8,
  rowPadding: 12,
  folderPadding: 12,
  deviceGlyph: 13,
  deviceGap: 4,
  switcherHeight: 44,
  sectionGlyph: 17,
  switcherTarget: 44,
  switcherInset: 2,
  switcherNamePadding: 12,
  switcherNameGap: 5,
  switcherNameSize: 17,
  switcherNameScaleCap: 1.3,
  switcherNameCharShare: 0.6,
  toolbarEdges: 32,
  toolbarTrailing: 128,
  toolbarGap: 16,
  runningBar: 3,
  runningCancelGlyph: 20,
  retryHeight: 30,
} as const;

export const listRowIconSide = (fontScale: number) => listRowLayout.icon * Math.min(fontScale, listRowLayout.iconScaleCap);

export type ListRowTitleSpace = { fontScale: number; titleWidth: number | null };

export const listRowTitleLines = ({ fontScale, titleWidth }: ListRowTitleSpace) => {
  if (fontScale >= listRowLayout.largeTextScale) return listRowLayout.largeTextTitleLines;
  if (titleWidth !== null && titleWidth < listRowLayout.narrowTitleWidth * fontScale) return listRowLayout.narrowTitleLines;
  return listRowLayout.titleLines;
};

export type LibrarySwitcherFrame = { x: number; width: number };

export type LibrarySwitcherChrome = "toolbar" | "drawn";

export const librarySwitcherInset = (chrome: LibrarySwitcherChrome) => (chrome === "drawn" ? libraryLayout.switcherInset : 0);

export const librarySwitcherFaceHeight = (chrome: LibrarySwitcherChrome) => libraryLayout.switcherHeight - librarySwitcherInset(chrome) * 2;

export const librarySwitcherNameScale = (fontScale: number) => Math.min(Math.max(fontScale, 1), libraryLayout.switcherNameScaleCap);

export function librarySwitcherShowsName(name: string, fontScale: number, segments: number, budget: number, chrome: LibrarySwitcherChrome): boolean {
  const L = libraryLayout;
  const nameWidth = name.length * L.switcherNameSize * librarySwitcherNameScale(fontScale) * L.switcherNameCharShare;
  const selected = L.switcherNamePadding * 2 + L.sectionGlyph + L.switcherNameGap + nameWidth;
  return selected + (segments - 1) * L.switcherTarget + librarySwitcherInset(chrome) * 2 <= budget;
}

export const libraryToolbarSwitcherBudget = (windowWidth: number) => windowWidth - libraryLayout.toolbarEdges - libraryLayout.toolbarTrailing - libraryLayout.toolbarGap;

export function librarySegmentAt(x: number, frames: readonly (LibrarySwitcherFrame | undefined)[]): number {
  let nearest = -1;
  let distance = Infinity;
  frames.forEach((frame, index) => {
    if (!frame) return;
    if (x >= frame.x && x < frame.x + frame.width) {
      nearest = index;
      distance = 0;
      return;
    }
    const away = Math.min(Math.abs(x - frame.x), Math.abs(x - (frame.x + frame.width)));
    if (distance > 0 && away < distance) {
      nearest = index;
      distance = away;
    }
  });
  return nearest;
}
