import { sanitizeTheme, type ProfileTheme } from "@ardia/core/src/theme.ts";
import { BAR_TINTS, type BarTint, type InterfaceStyleChoice, type SchemeChoice } from "../../lib/appearance.ts";
import { isAutoArchiveInterval, STANDARD_AUTO_ARCHIVE, type AutoArchiveInterval } from "../tabs/tabModels.ts";
import { MENU_ACTION_USES_PATTERN } from "../page/menuActionOrder.ts";

export type NightShadeMode = "disabled" | "automatic" | "always";
export type SwipeNavigationMode = "anywhere" | "screenEdges" | "disabled";
export type AppLinkPreference = "ardia" | "app";
export type PresetColor = "plum" | "blue" | "purple" | "pink" | "red" | "orange" | "yellow" | "green" | "neutral";
export type ColorChoice = PresetColor | "custom";
export type PresetThemes = Partial<Record<PresetColor, ProfileTheme>>;

export const PRESET_COLORS: readonly PresetColor[] = ["plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral"];

export type Preferences = {
  autoArchiveInterval: AutoArchiveInterval;
  nightShade: NightShadeMode;
  swipeNavigation: SwipeNavigationMode;
  appLinks: AppLinkPreference;
  searchSuggestions: boolean;
  searchEngineId: string;
  collapsesBottomBar: boolean | null;
  autoOpensKeyboard: boolean;
  hasFinishedOnboarding: boolean;
  archiveCardShown: boolean;
  tabSwipeHintShown: boolean;
  colorChoice: ColorChoice | null;
  customTheme: ProfileTheme | null;
  presetThemes: PresetThemes;
  dynamicColors: boolean | null;
  materialYou: boolean;
  barMatchesPage: boolean;
  barTint: BarTint;
  tintsNewTabMenu: boolean;
  appIconTintWithTheme: boolean;
  appIconFollowsTheme: boolean;
  interfaceStyle: InterfaceStyleChoice;
  schemeChoice: SchemeChoice;
  readerStep: number;
  keyboardHeights: string;
  pageMenuActionUses: string;
  readerSerif: boolean;
  readerTheme: "light" | "sepia" | "dark" | null;
  pageBorder: boolean;
  pageCornerRadius: number;
  glassClarity: number;
  autoPictureInPicture: boolean;
  keepsPlaying: boolean;
  miniPlayer: boolean;
  miniPlayerEverySpace: boolean;
  mediaSkipSeconds: MediaSkipSeconds;
  clearsDataOnExit: boolean;
};

export type MediaSkipSeconds = 10 | 15 | 30;

export const MEDIA_SKIP_CHOICES: readonly MediaSkipSeconds[] = [10, 15, 30];

export const PAGE_CORNER_RADIUS = Object.freeze({ min: 0, max: 24, standard: 16 });

export const clampPageCornerRadius = (radius: number) => (Number.isFinite(radius) ? Math.min(PAGE_CORNER_RADIUS.max, Math.max(PAGE_CORNER_RADIUS.min, Math.round(radius))) : PAGE_CORNER_RADIUS.standard);

export const GLASS_CLARITY_STANDARD = 0.5;

const GLASS_CLARITY_STEPS = 100;

export const clampGlassClarity = (clarity: number | null | undefined) =>
  typeof clarity === "number" && Number.isFinite(clarity) ? Math.round(Math.min(1, Math.max(0, clarity)) * GLASS_CLARITY_STEPS) / GLASS_CLARITY_STEPS : GLASS_CLARITY_STANDARD;

export const DEFAULT_PREFERENCES: Preferences = {
  autoArchiveInterval: STANDARD_AUTO_ARCHIVE,
  nightShade: "disabled",
  swipeNavigation: "screenEdges",
  appLinks: "ardia",
  searchSuggestions: true,
  searchEngineId: "google",
  collapsesBottomBar: null,
  autoOpensKeyboard: false,
  hasFinishedOnboarding: false,
  archiveCardShown: false,
  tabSwipeHintShown: false,
  colorChoice: null,
  customTheme: null,
  presetThemes: {},
  dynamicColors: null,
  materialYou: false,
  barMatchesPage: true,
  barTint: "none",
  tintsNewTabMenu: false,
  appIconTintWithTheme: true,
  appIconFollowsTheme: false,
  interfaceStyle: "glass",
  schemeChoice: "matchMac",
  readerStep: 2,
  keyboardHeights: "",
  pageMenuActionUses: "",
  readerSerif: true,
  readerTheme: null,
  pageBorder: true,
  pageCornerRadius: PAGE_CORNER_RADIUS.standard,
  glassClarity: GLASS_CLARITY_STANDARD,
  autoPictureInPicture: true,
  keepsPlaying: true,
  miniPlayer: true,
  miniPlayerEverySpace: false,
  mediaSkipSeconds: 15,
  clearsDataOnExit: false,
};

export const PREFERENCE_KEYS: Record<keyof Preferences, string> = {
  autoArchiveInterval: "tabs.autoArchiveInterval",
  nightShade: "browsing.nightShade",
  swipeNavigation: "browsing.swipeNavigation",
  appLinks: "browsing.appLinks",
  searchSuggestions: "browsing.searchSuggestions",
  searchEngineId: "browsing.searchEngine",
  collapsesBottomBar: "settings.collapseBottomBar",
  autoOpensKeyboard: "settings.autoOpenKeyboard",
  hasFinishedOnboarding: "settings.finishedOnboarding",
  archiveCardShown: "tabs.archiveCardShown",
  tabSwipeHintShown: "tabs.swipeHintShown",
  colorChoice: "settings.color",
  customTheme: "settings.customTheme",
  presetThemes: "settings.presetThemes",
  dynamicColors: "settings.dynamicColors",
  materialYou: "settings.materialYou",
  barMatchesPage: "settings.barMatchesPage",
  barTint: "settings.barTint",
  tintsNewTabMenu: "settings.tintNewTabMenu",
  appIconTintWithTheme: "settings.appIconTintWithTheme",
  appIconFollowsTheme: "settings.appIconFollowsTheme",
  interfaceStyle: "settings.interfaceStyle",
  schemeChoice: "settings.schemeChoice",
  readerStep: "reader.sizeStep",
  keyboardHeights: "search.keyboardHeights",
  pageMenuActionUses: "pageMenu.actionUses",
  readerSerif: "reader.serif",
  readerTheme: "reader.theme",
  pageBorder: "browsing.pageBorder",
  pageCornerRadius: "browsing.pageCornerRadius",
  glassClarity: "settings.glassClarity",
  autoPictureInPicture: "media.autoPictureInPicture",
  keepsPlaying: "media.keepsPlaying",
  miniPlayer: "media.miniPlayer",
  miniPlayerEverySpace: "media.miniPlayerEverySpace",
  mediaSkipSeconds: "media.skipSeconds",
  clearsDataOnExit: "privacy.clearDataOnExit",
};

const oneOf =
  <T extends string>(values: readonly T[]) =>
  (raw: string): T | undefined =>
    (values as readonly string[]).includes(raw) ? (raw as T) : undefined;

function storedTheme(raw: string): ProfileTheme | undefined {
  try {
    return sanitizeTheme(JSON.parse(raw)) ?? undefined;
  } catch {
    return undefined;
  }
}

function storedPresetThemes(raw: string): PresetThemes | undefined {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined;
    const kept: PresetThemes = {};
    for (const color of PRESET_COLORS) {
      const theme = sanitizeTheme((parsed as Record<string, unknown>)[color]);
      if (theme) kept[color] = theme;
    }
    return kept;
  } catch {
    return undefined;
  }
}

const ANDROID_LEGACY_SWIPE: Record<string, SwipeNavigationMode | undefined> = { edges: "screenEdges", off: "disabled" };

const flag = (raw: string) => (raw === "true" ? true : raw === "false" ? false : undefined);

const PARSERS: { [K in keyof Preferences]: (raw: string) => Preferences[K] | undefined } = {
  autoArchiveInterval: (raw) => (isAutoArchiveInterval(raw) ? raw : undefined),
  nightShade: oneOf<NightShadeMode>(["disabled", "automatic", "always"]),
  swipeNavigation: (raw) =>
    Object.hasOwn(ANDROID_LEGACY_SWIPE, raw)
      ? ANDROID_LEGACY_SWIPE[raw]
      : oneOf<SwipeNavigationMode>(["anywhere", "screenEdges", "disabled"])(raw),
  appLinks: oneOf<AppLinkPreference>(["ardia", "app"]),
  searchSuggestions: flag,
  searchEngineId: (raw) => raw || undefined,
  collapsesBottomBar: flag,
  autoOpensKeyboard: flag,
  hasFinishedOnboarding: flag,
  archiveCardShown: flag,
  tabSwipeHintShown: flag,
  colorChoice: oneOf<ColorChoice>([...PRESET_COLORS, "custom"]),
  customTheme: storedTheme,
  presetThemes: storedPresetThemes,
  dynamicColors: flag,
  materialYou: flag,
  barMatchesPage: flag,
  barTint: oneOf<BarTint>(BAR_TINTS),
  tintsNewTabMenu: flag,
  appIconTintWithTheme: flag,
  appIconFollowsTheme: flag,
  interfaceStyle: oneOf<InterfaceStyleChoice>(["glass", "classic"]),
  schemeChoice: oneOf<SchemeChoice>(["matchMac", "system", "light", "dark"]),
  readerStep: (raw) => (/^\d$/.test(raw) && Number(raw) <= 6 ? Number(raw) : undefined),
  keyboardHeights: (raw) => (/^(\d{1,4}x\d{1,4}=\d{1,4})?(;\d{1,4}x\d{1,4}=\d{1,4}){0,3}$/.test(raw) ? raw : undefined),
  pageMenuActionUses: (raw) => (MENU_ACTION_USES_PATTERN.test(raw) ? raw : undefined),
  readerSerif: flag,
  readerTheme: oneOf<"light" | "sepia" | "dark">(["light", "sepia", "dark"]),
  pageBorder: flag,
  pageCornerRadius: (raw) => (/^-?\d{1,4}(\.\d+)?$/.test(raw) ? clampPageCornerRadius(Number(raw)) : undefined),
  glassClarity: (raw) => (/^-?\d{1,4}(\.\d+)?$/.test(raw) ? clampGlassClarity(Number(raw)) : undefined),
  autoPictureInPicture: flag,
  keepsPlaying: flag,
  miniPlayer: flag,
  miniPlayerEverySpace: flag,
  mediaSkipSeconds: (raw) => MEDIA_SKIP_CHOICES.find((choice) => String(choice) === raw),
  clearsDataOnExit: flag,
};

export const acceptsPreference = (name: keyof Preferences, raw: string) => PARSERS[name](raw) !== undefined;

export const defaultPreferences = (platform?: string): Preferences => ({ ...DEFAULT_PREFERENCES, collapsesBottomBar: platform === "android" || platform === "ios", materialYou: platform === "android" });

export function parsePreferences(stored: Record<string, string>, platform?: string): Preferences {
  const out = { ...defaultPreferences(platform) } as Record<keyof Preferences, unknown>;
  for (const name of Object.keys(PREFERENCE_KEYS) as (keyof Preferences)[]) {
    const raw = stored[PREFERENCE_KEYS[name]];
    if (raw === undefined) continue;
    const value = PARSERS[name](raw);
    if (value !== undefined) out[name] = value;
  }
  if (platform === "android") out.materialYou = stored[PREFERENCE_KEYS.materialYou] === "true" || out.interfaceStyle !== "classic";
  return out as Preferences;
}

export const serializePreference = <K extends keyof Preferences>(value: Preferences[K]): string | null =>
  value === null ? null : typeof value === "object" ? JSON.stringify(value) : String(value);
