import { useEffect } from "react";
import { AppState } from "react-native";
import { appIcon } from "../../platform/appIcon";
import { countUsage } from "../telemetry/telemetry";
import { showToast } from "../toasts/store";
import { APP_ICON_COPY, appIconPickerOffered, tintColorOf, type TintLook } from "../../lib/appIcons";
import { createAppIconStore } from "./appIconRules";
import { offerAppIconPage } from "./nav";
import { launchLookNeedsSync, launchLookSourcesLoaded } from "../../lib/launchLook";
import { useBoot } from "../app/boot";
import { syncOffered } from "../sync/offer";
import { useSync } from "../sync/store";
import { useAppearanceDesign } from "./appearance";
import { currentPreferences, setPreference, usePreferences } from "./store";
import { useThemeDraft } from "./themeDraft";

const appIcons = createAppIconStore(appIcon, {
  following: { read: () => currentPreferences().appIconFollowsTheme, write: (following) => setPreference("appIconFollowsTheme", following) },
  waitsForTheme: () => useThemeDraft.getState().draft !== null,
  changed: () => countUsage("app_icons_changed"),
  failed: () => {
    countUsage("app_icon_changes_failed");
    showToast({ title: APP_ICON_COPY.failed, icon: "warning", outcome: "error" });
  },
});

export const useAppIcon = appIcons.store;

export const refreshAppIcon = appIcons.load;

export const chooseAppIcon = (id: string) => void appIcons.choose(id);

export const useAppIconOffered = () => useAppIcon((s) => appIconPickerOffered(s.offered));

export const useDefaultAppIcon = () => useAppIcon((s) => s.defaultIcon);

export const setAppIconTintWithTheme = (on: boolean) => setPreference("appIconTintWithTheme", on);

offerAppIconPage(() => appIconPickerOffered(useAppIcon.getState().offered));

const THEME_PREFERENCES = ["colorChoice", "customTheme", "presetThemes", "schemeChoice", "appIconTintWithTheme"] as const;

let stopNoting: (() => void) | null = null;

export function noteAppIconThemeChoices() {
  stopNoting?.();
  stopNoting = usePreferences.subscribe((now, before) => {
    if (THEME_PREFERENCES.some((name) => now[name] !== before[name])) appIcons.noteThemeChosen();
  });
}

function useThemeSettled(): boolean {
  const ready = useBoot((s) => s.ready);
  const syncLoaded = useSync((s) => s.loaded);
  const design = useAppearanceDesign((s) => s.design);
  const needsSync = usePreferences(({ colorChoice, schemeChoice }) => launchLookNeedsSync({ colorChoice, schemeChoice, design }));
  const drafting = useThemeDraft((s) => s.draft !== null);
  return !drafting && launchLookSourcesLoaded({ ready, syncOffered: syncOffered(), syncLoaded, needsSync });
}

export function useAppIconFollowsTheme(look: TintLook, dark: boolean, swatches: readonly { key: string; swatch: string }[]) {
  const on = usePreferences((p) => p.appIconTintWithTheme);
  const color = tintColorOf(look, swatches);
  const settled = useThemeSettled();
  const choices = useAppIcon((s) => s.themeChoices);
  useEffect(() => {
    if (!settled) return;
    const follow = () => {
      if (AppState.currentState === "active") void appIcons.follow({ on, color, dark });
    };
    follow();
    const listener = AppState.addEventListener("change", (state) => state === "active" && follow());
    return () => listener.remove();
  }, [on, color, dark, settled, choices]);
}
