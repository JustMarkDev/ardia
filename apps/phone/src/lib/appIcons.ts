import { parseColor, rgbToHsl } from "./color.ts";

export type AppIconStyle = "glass" | "paint";

export const APP_ICON_STYLES: readonly AppIconStyle[] = ["glass", "paint"];

export const APP_ICON_STYLE_NAMES: Record<AppIconStyle, string> = { glass: "Glass", paint: "Paint" };

export const DEFAULT_APP_ICON = "default";

const PAINT_SUFFIX = "-flat";

const GLASS_ICONS = [
  { id: "default", name: "Default" },
  { id: "midnight", name: "Midnight" },
  { id: "daylight", name: "Daylight" },
  { id: "plum", name: "Plum" },
  { id: "ocean", name: "Ocean" },
  { id: "mono", name: "Mono" },
  { id: "noir", name: "Noir" },
] as const;

export type AppIconChoice = { id: string; name: string; style: AppIconStyle };

export const APP_ICONS: readonly AppIconChoice[] = [
  ...GLASS_ICONS.map((icon) => ({ ...icon, style: "glass" as const })),
  ...GLASS_ICONS.map((icon) => ({ id: `${icon.id}${PAINT_SUFFIX}`, name: icon.name, style: "paint" as const })),
];

export const APP_ICON_IDS = APP_ICONS.map((icon) => icon.id);

export const TINT_COLORS = ["plum", "blue", "purple", "pink", "red", "orange", "yellow", "green"] as const;

export type TintColor = (typeof TINT_COLORS)[number];

const TINT_PREFIX = "tinted-";

export const tintedAppIcon = (color: TintColor, dark: boolean) => `${TINT_PREFIX}${color}${dark ? "-dark" : ""}`;

export const TINTED_APP_ICON_IDS = TINT_COLORS.flatMap((color) => [tintedAppIcon(color, false), tintedAppIcon(color, true)]);

export const isTintedAppIcon = (id: string) => TINTED_APP_ICON_IDS.includes(id);

export const isTintColor = (color: string | null): color is TintColor => color !== null && (TINT_COLORS as readonly string[]).includes(color);

export const pickedAppIcon = (id: string) => (isTintedAppIcon(id) ? DEFAULT_APP_ICON : id);

export function offeredTints(choices: readonly string[]): string[] {
  const given = new Set(choices);
  return TINTED_APP_ICON_IDS.filter((id) => given.has(id));
}

const NEUTRAL_SATURATION = 0.06;

const hslOf = (hex: string) => {
  const [r, g, b] = parseColor(hex);
  return rgbToHsl(r / 255, g / 255, b / 255);
};

const hueGap = (a: number, b: number) => Math.min(Math.abs(a - b), 1 - Math.abs(a - b));

export type TintLook = { preset: string | null; swatch: string; isNeutral: boolean };

export function tintColorOf(look: TintLook, swatches: readonly { key: string; swatch: string }[]): TintColor | null {
  if (look.isNeutral) return null;
  if (isTintColor(look.preset)) return look.preset;
  const [hue, saturation] = hslOf(look.swatch);
  if (saturation < NEUTRAL_SATURATION) return null;
  let nearest: TintColor | null = null;
  let gap = Infinity;
  for (const { key, swatch } of swatches) {
    if (!isTintColor(key)) continue;
    const next = hueGap(hue, hslOf(swatch)[0]);
    if (next < gap) {
      gap = next;
      nearest = key;
    }
  }
  return nearest;
}

export type TintWish = { on: boolean; color: TintColor | null; dark: boolean };

export const wantedDefaultIcon = ({ on, color, dark }: TintWish, tints: readonly string[]): string => {
  if (!on || color === null) return DEFAULT_APP_ICON;
  const id = tintedAppIcon(color, dark);
  return tints.includes(id) ? id : DEFAULT_APP_ICON;
};

export function tintFollowUp(current: string, wanted: string, themeChosen: boolean): string | null {
  if (current === wanted) return null;
  if (isTintedAppIcon(current)) return wanted;
  return current === DEFAULT_APP_ICON && themeChosen ? wanted : null;
}

export const APP_ICON_COPY = {
  title: "App Icon",
  failed: "Couldn’t Change the App Icon",
  androidFooter: "The icon changes when you leave Ardia. If Ardia disappears from your home screen, add it again from the app list.",
  tint: "Tint with Theme",
  tintFooter: "The Default icon takes your color and turns light or dark with Ardia.",
} as const;

const iconOf = (id: string) => APP_ICONS.find((icon) => icon.id === pickedAppIcon(id));

export const isAppIcon = (id: string) => iconOf(id) !== undefined;

export const styleOf = (id: string): AppIconStyle => iconOf(id)?.style ?? "glass";

export const nameOf = (id: string) => iconOf(id)?.name ?? GLASS_ICONS[0].name;

export const appIconSummary = (id: string) => (styleOf(id) === "paint" ? `${nameOf(id)}, ${APP_ICON_STYLE_NAMES.paint}` : nameOf(id));

export const appIconAccessibilityLabel = (id: string) => (styleOf(id) === "paint" ? `${nameOf(id)}, ${APP_ICON_STYLE_NAMES.paint.toLowerCase()}` : nameOf(id));

export function offeredAppIcons(choices: readonly string[]): string[] {
  const given = new Set(choices);
  return APP_ICON_IDS.filter((id) => given.has(id));
}

export const appIconsInStyle = (offered: readonly string[], style: AppIconStyle) => offered.filter((id) => styleOf(id) === style);

export const appIconStylesOffered = (offered: readonly string[]) => APP_ICON_STYLES.filter((style) => appIconsInStyle(offered, style).length > 0);

export const appIconPickerOffered = (offered: readonly string[]) => offered.some((id) => id !== DEFAULT_APP_ICON);

export const appIconRows = <T>(ids: readonly T[], perRow: number): T[][] => Array.from({ length: Math.ceil(ids.length / perRow) }, (_, row) => ids.slice(row * perRow, row * perRow + perRow));

export const appIconSettingProps = (offered: readonly string[], current: string): { setting_app_icon?: string } =>
  appIconPickerOffered(offered) && isAppIcon(current) ? { setting_app_icon: pickedAppIcon(current) } : {};
