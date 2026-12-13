import { Appearance, Platform, useColorScheme } from "react-native";
import { create } from "zustand";
import { appearanceSummary, appliedDark, chromeStyle, macLookOf, materialDarkScheme, preferredScheme, type ChromeStyle, type PreferredScheme } from "../../lib/appearance";
import type { Design } from "../../lib/design";
import { activeCustomLook, themedScheme, type CustomLook } from "../../lib/profileLook";
import { overrideColorScheme, overridePageScheme } from "../../platform/look";
import { useReduceTransparency } from "../app/systemLook";
import { shownSpace, syncData, useSync } from "../sync/store";
import { currentPreferences, usePreferences } from "./store";
import { currentCustomTheme, useThemeDraft } from "./themeDraft";
import { syncOffered } from "../../platform/system";

export const useAppearanceDesign = create<{ design: Design }>()(() => ({ design: "original" }));

export const usePageDark = create<{ dark: boolean | null }>()(() => ({ dark: null }));

export const notePageDark = (dark: boolean) => usePageDark.setState({ dark });

export const useMacLook = () => useSync((s) => macLookOf(s.status.isEnabled, s.view.look));

function currentActiveCustomLook(theme = currentCustomTheme()): CustomLook | null {
  const sync = syncData();
  return activeCustomLook(currentPreferences().colorChoice, theme, sync.status.isEnabled, shownSpace(sync));
}

const schemeFor = (design: Design, preferred: PreferredScheme, custom: CustomLook | null): PreferredScheme => (design === "material" ? preferred : themedScheme(custom, preferred));

const usePreferredSchemeNow = create<{ scheme: PreferredScheme }>()(() => ({ scheme: null }));

let followsPreferredScheme = false;

const refreshPreferredScheme = () => {
  const scheme = currentPreferredScheme();
  if (usePreferredSchemeNow.getState().scheme !== scheme) usePreferredSchemeNow.setState({ scheme });
};

function followPreferredScheme() {
  if (followsPreferredScheme) return;
  followsPreferredScheme = true;
  refreshPreferredScheme();
  useAppearanceDesign.subscribe(refreshPreferredScheme);
  usePreferences.subscribe(refreshPreferredScheme);
  useSync.subscribe(refreshPreferredScheme);
  useThemeDraft.subscribe(refreshPreferredScheme);
}

export function usePreferredScheme(): PreferredScheme {
  followPreferredScheme();
  return usePreferredSchemeNow((s) => s.scheme);
}

function currentChosenScheme(): PreferredScheme {
  const { status, view } = syncData();
  return preferredScheme(useAppearanceDesign.getState().design, currentPreferences().schemeChoice, macLookOf(status.isEnabled, view.look));
}

function currentPreferredScheme(theme = currentCustomTheme()): PreferredScheme {
  return schemeFor(useAppearanceDesign.getState().design, currentChosenScheme(), currentActiveCustomLook(theme));
}


export const themeFixesScheme = (): boolean => currentPreferredScheme() !== currentChosenScheme();

export function currentDarkScheme(): boolean {
  return appliedDark(currentPreferredScheme(), Appearance.getColorScheme() === "dark");
}

export function usePageDarkScheme(): boolean {
  const reported = usePageDark((s) => s.dark);
  const design = useAppearanceDesign((s) => s.design);
  const choice = usePreferences((p) => p.schemeChoice);
  const chosen = preferredScheme(design, choice, useMacLook());
  const system = useColorScheme() === "dark";
  return reported ?? appliedDark(chosen, system);
}

export function useDarkScheme(): boolean {
  const system = useColorScheme() === "dark";
  return appliedDark(usePreferredScheme(), system);
}

export function useMaterialDarkScheme(): boolean {
  const reported = usePageDark((s) => s.dark);
  const choice = usePreferences((p) => p.schemeChoice);
  const mac = useMacLook();
  const system = useColorScheme() === "dark";
  return materialDarkScheme(choice, mac, system, reported);
}

export function useChromeStyle(): ChromeStyle {
  const design = useAppearanceDesign((s) => s.design);
  const choice = usePreferences((p) => p.interfaceStyle);
  const reduceTransparency = useReduceTransparency();
  return chromeStyle(design, choice, reduceTransparency);
}

export const useGlassClarity = () => usePreferences((p) => p.glassClarity);

export function useAppearanceSummary(colorName: (choice: string) => string): string {
  const color = usePreferences((p) => p.colorChoice);
  const style = usePreferences((p) => (Platform.OS === "android" && p.materialYou ? null : p.interfaceStyle));
  const scheme = usePreferences((p) => p.schemeChoice);
  return appearanceSummary(color === null ? null : colorName(color), style, scheme, syncOffered());
}

let overridden: PreferredScheme = null;
let pageScheme: PreferredScheme | undefined;
let following = false;

function applyColorScheme() {
  const pages = currentChosenScheme();
  if (pages !== pageScheme) {
    pageScheme = pages;
    void overridePageScheme(pages).then((dark) => {
      if (dark !== null && pageScheme === pages) notePageDark(dark);
    });
  }
  const next = currentPreferredScheme();
  if (next === overridden) return;
  overridden = next;
  overrideColorScheme(next);
}

export function setAppearanceDesign(design: Design) {
  useAppearanceDesign.setState({ design });
  if (!following) {
    following = true;
    usePreferences.subscribe(applyColorScheme);
    useSync.subscribe(applyColorScheme);
    useThemeDraft.subscribe(applyColorScheme);
  }
  applyColorScheme();
}
