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

export const APP_ICON_COPY = {
  title: "App Icon",
  failed: "Couldn’t Change the App Icon",
  androidFooter: "The icon changes when you leave Ardia. If Ardia disappears from your home screen, add it again from the app list.",
} as const;

const iconOf = (id: string) => APP_ICONS.find((icon) => icon.id === id);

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
  appIconPickerOffered(offered) && isAppIcon(current) ? { setting_app_icon: current } : {};
