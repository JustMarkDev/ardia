import type { Design } from "./design";

export type InterfaceStyleChoice = "glass" | "classic";
export type AndroidInterfaceStyle = "material" | "classic";
export type SchemeChoice = "matchMac" | "system" | "light" | "dark";
export type BarTint = "bar" | "plus" | "none";
export type ChromeStyle = "glass" | "classic";
export type PreferredScheme = "light" | "dark" | null;
export type MacLook = { interfaceStyle: "glass" | "classic" | null; appearance: "auto" | "light" | "dark" | null };

export const INTERFACE_STYLES: readonly InterfaceStyleChoice[] = ["glass", "classic"];
export const ANDROID_INTERFACE_STYLES: readonly AndroidInterfaceStyle[] = ["material", "classic"];
export const SCHEME_CHOICES: readonly SchemeChoice[] = ["matchMac", "system", "light", "dark"];
export const BAR_TINTS: readonly BarTint[] = ["bar", "plus", "none"];

export const INTERFACE_STYLE_NAMES: Record<InterfaceStyleChoice, string> = { glass: "Glass", classic: "Classic" };
export const SCHEME_NAMES: Record<SchemeChoice, string> = { matchMac: "Match My Mac", system: "System", light: "Light", dark: "Dark" };
export const BAR_MATCH_WORDS = { title: "Match Bar to Page", footer: "When off, the bar stays light or dark with the app." } as const;

export const BAR_TINT_WORDS = { title: "Bar Tint", footer: "Gives the bar's glass the current Space's color. The start page stays clear, since its background already has the color." } as const;
export const PLUS_MENU_TINT_WORDS = { title: "Tint New Tab Menu" } as const;
export const BAR_TINT_NAMES: Record<BarTint, string> = { bar: "Whole Bar", plus: "New Tab Button", none: "None" };

export const barMatchOffered = (design: Design) => design === "redesigned";

export const macLookOf = (syncEnabled: boolean, look: MacLook | null | undefined): MacLook | null => (syncEnabled ? (look ?? null) : null);

export function chromeStyle(design: Design, choice: InterfaceStyleChoice, reduceTransparency: boolean): ChromeStyle {
  if (design !== "redesigned") return "glass";
  return !reduceTransparency && choice === "glass" ? "glass" : "classic";
}

export function preferredScheme(design: Design, choice: SchemeChoice, mac: MacLook | null): PreferredScheme {
  if (design === "original" || choice === "system") return null;
  if (choice === "light" || choice === "dark") return choice;
  return mac?.appearance === "light" || mac?.appearance === "dark" ? mac.appearance : null;
}

export type GlassClarityOffer = "adjustable" | "reduced" | "hidden";

export function glassClarityOffer(design: Design, choice: InterfaceStyleChoice, reduceTransparency: boolean, glassIsNative: boolean): GlassClarityOffer {
  if (design !== "redesigned" || !glassIsNative || choice !== "glass") return "hidden";
  return reduceTransparency ? "reduced" : "adjustable";
}

export const appliedDark = (preferred: PreferredScheme, systemDark: boolean) => (preferred === null ? systemDark : preferred === "dark");

export const materialDarkScheme = (choice: SchemeChoice, mac: MacLook | null, systemDark: boolean, reportedPageDark: boolean | null = null) =>
  appliedDark(preferredScheme("material", choice, mac), reportedPageDark ?? systemDark);

export const androidInterfaceStylesStack = (fontScale: number, accessibilityThreshold: number) => fontScale >= accessibilityThreshold;

export const selectedAndroidInterfaceStyle = (material: boolean): AndroidInterfaceStyle => (material ? "material" : "classic");

export function androidInterfaceStyleChange(
  current: { material: boolean; interfaceStyle: InterfaceStyleChoice },
  choice: AndroidInterfaceStyle,
): { interfaceStyle?: InterfaceStyleChoice; materialYou?: boolean } | null {
  if (choice === "material") return current.material ? null : { materialYou: true };
  if (!current.material && current.interfaceStyle === "classic") return null;
  return {
    ...(current.interfaceStyle === "classic" ? {} : { interfaceStyle: "classic" as const }),
    ...(current.material ? { materialYou: false } : {}),
  };
}

export function appearanceColorSection(material: boolean, wallpaper: boolean) {
  return {
    showsDynamicColors: material,
    showsColorSwatches: !wallpaper,
    customAvailable: !material,
    footer: wallpaper ? "Uses your device wallpaper colors." : material ? "Custom themes are available in Classic." : undefined,
  };
}

export const offeredScheme = (choice: SchemeChoice, offersSync: boolean): SchemeChoice => (offersSync || choice !== "matchMac" ? choice : "system");

export function appearanceSummary(colorName: string | null, shownStyle: InterfaceStyleChoice | null, shownScheme: SchemeChoice, offersSync = true): string {
  const scheme = offeredScheme(shownScheme, offersSync);
  const parts = [colorName, shownStyle === null || shownStyle === "glass" ? null : INTERFACE_STYLE_NAMES[shownStyle], scheme === "matchMac" ? null : SCHEME_NAMES[scheme]].filter((part): part is string => part !== null);
  return parts.length ? parts.join(", ") : "Match My Mac";
}

const TELEMETRY_SCHEME = { matchMac: "match_mac", system: "system", light: "light", dark: "dark" } as const;

export const colorChoiceTelemetry = (choice: string | null): "match_mac" | "preset" | "custom" => (choice === null ? "match_mac" : choice === "custom" ? "custom" : "preset");

export type GlassRender = "lens" | "frost" | "clear" | "solid" | "classic" | "native" | "none";

export function glassRenderTelemetry(os: string, design: Design, chrome: ChromeStyle, nativeRender: "lens" | "frost" | "clear" | "solid" | null): GlassRender {
  if (design === "material") return "none";
  if (chrome === "classic") return "classic";
  return nativeRender ?? (os === "ios" ? "native" : "solid");
}

export const macInterfaceStyleTelemetry = (mac: MacLook | null): "glass" | "classic" | "none" => mac?.interfaceStyle ?? "none";

export const appearanceTelemetry = (style: InterfaceStyleChoice, scheme: SchemeChoice, mac: MacLook | null) => ({ interface_style: style, mac_interface_style: macInterfaceStyleTelemetry(mac), color_scheme: TELEMETRY_SCHEME[scheme] });

export const TABS_STYLE_FOOTER = "How your open tabs are laid out. Swipe up on the bottom bar to see them.";
