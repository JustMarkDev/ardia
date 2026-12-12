import { useEffect, useRef } from "react";
import { StyleSheet, View } from "react-native";
import { BottomSheet, Host, NavigationDestination, NavigationStack, RNHostView, VStack } from "@expo/ui/swift-ui";
import { accessibilityHidden, ignoreSafeArea, navigationBarTitleDisplayMode, navigationTitle } from "@expo/ui/swift-ui/modifiers";
import { refreshSettings } from "../../state/settings/actions";
import { useAppIconOffered } from "../../state/settings/appIcon";
import { useSettingsNav } from "../../state/settings/hooks";
import { closeSettingsFrom, followSettingsPath, settingsDestinationKeys, settingsPath, settingsRouteFromKey, type SettingsRoute } from "../../state/settings/nav";
import { noteToastHostSettings, useToastHost } from "../../state/toasts/store";
import { nativeLookColors } from "../../lib/profileLook";
import { PHONE_SHARING_COPY } from "../../lib/telemetryCopy";
import { destinationWords, syncWords } from "../../lib/sharedWords";
import { LookBackdrop, modifierList, profileLook, neverBounces, settingsChrome, settingsUIAvailable, useProfileLook, useTheme } from "../ui";
import { useNativeChromeUsesGlass, usePublishNativeChromeLook } from "./nativeChromeLook";
import { ExpoAppearancePage } from "./ExpoAppearancePage";
import { ExpoAppIconPage } from "./ExpoAppIconPage";
import { APP_ICON_COPY } from "../../lib/appIcons";
import { ExpoSiteSettingsPage } from "./ExpoSiteSettingsPage";
import { ExpoSyncPage } from "./ExpoSyncPage";
import { ExpoSyncConnectPage } from "./ExpoSyncConnectPage";
import { ExpoPhrasePage } from "./ExpoPhrasePage";
import { ExpoSearchEnginePage } from "./ExpoSearchEnginePage";
import { ExpoBrowseForMePage } from "./ExpoBrowseForMePage";
import { ExpoFilterListPage, ExpoFilterListsPage, ExpoMyFiltersPage, ExpoTrustedSitesPage } from "./ExpoBlockingPages";
import { ExpoClearDataPage } from "./ExpoClearDataPage";
import { ExpoAboutPage, ExpoLicensesPage, ExpoTalkToMeNoticesPage } from "./ExpoAboutPages";
import { ExpoDefaultBrowserPage, ExpoWhatsSentPage } from "./ExpoInfoPages";
import { ExpoSettingsRoot } from "./ExpoSettingsRoot";
import { ExpoPasswordsPage } from "./ExpoPasswordsPage";
import { ExpoExperimentalPane, ExpoGeneralPane, ExpoPictureInPicturePane, ExpoSearchPane, ExpoTabsPane } from "./ExpoSettingsPanes";
import { PICTURE_IN_PICTURE_COPY } from "../../state/media/copy";
import { ExpoSettingsDone } from "./ExpoSettingsDone";
import { SettingsHostedContext } from "./SettingsKit";
import { SettingsPageFor } from "./SettingsView";
import { SettingsPageOpenedContext } from "./settingsOpened";

const CONVERTED: Partial<Record<SettingsRoute["page"], (props: { route: SettingsRoute }) => React.JSX.Element>> = {
  general: ExpoGeneralPane,
  tabs: ExpoTabsPane,
  pictureInPicture: ExpoPictureInPicturePane,
  search: ExpoSearchPane,
  experimental: ExpoExperimentalPane,
  appearance: ExpoAppearancePage,
  appIcon: ExpoAppIconPage,
  siteSettings: ExpoSiteSettingsPage,
  sync: ExpoSyncPage,
  syncConnect: ExpoSyncConnectPage,
  syncWords: ExpoPhrasePage,
  searchEngine: ExpoSearchEnginePage,
  browseForMe: ExpoBrowseForMePage,
  filterLists: ExpoFilterListsPage,
  filterList: ExpoFilterListPage,
  trustedSites: ExpoTrustedSitesPage,
  myFilters: ExpoMyFiltersPage,
  clearData: ExpoClearDataPage,
  defaultBrowser: ExpoDefaultBrowserPage,
  passwords: ExpoPasswordsPage,
  about: ExpoAboutPage,
  licenses: ExpoLicensesPage,
  talkToMeNotices: ExpoTalkToMeNoticesPage,
  whatsSent: ExpoWhatsSentPage,
};

const TITLES: Record<SettingsRoute["page"], string> = {
  root: destinationWords.settings,
  general: "General",
  tabs: "Tabs",
  pictureInPicture: PICTURE_IN_PICTURE_COPY.title,
  search: "Search",
  experimental: "Experimental",
  appearance: "Appearance",
  theme: "Theme",
  appIcon: APP_ICON_COPY.title,
  searchEngine: "Search Engine",
  browseForMe: "Browse for Me",
  pageSummary: "Pinch to Summarize",
  siteSettings: "Site Settings",
  filterLists: "Filter Lists",
  filterList: "Filter List",
  myFilters: "My Filters",
  trustedSites: "Trusted Sites",
  clearData: "Clear Browsing Data",
  sync: destinationWords.sync,
  defaultBrowser: "Default Browser",
  passwords: "Passwords",
  syncConnect: syncWords.connect,
  syncWords: syncWords.enterRecoveryPhrase,
  syncScan: syncWords.scanCode,
  about: "About Ardia",
  licenses: "Open Source Licenses",
  talkToMeNotices: "Talk to Me’s Engine",
  whatsSent: PHONE_SHARING_COPY.whatsSent,
};

export function ExpoSettingsStack() {
  const open = useSettingsNav((s) => s.open);
  useRefreshWhileOpen(open);
  if (!open) return null;
  return (
    <View testID="expoSettings" style={StyleSheet.absoluteFill}>
      {settingsUIAvailable() ? null : <LookBackdrop />}
      <Host style={styles.fill}>
        <SettingsNavigation />
      </Host>
    </View>
  );
}

export function ExpoSettingsSheet() {
  const open = useSettingsNav((s) => s.open);
  const generation = useSettingsNav((s) => s.generation);
  useRefreshWhileOpen(open);
  usePublishNativeChromeLook();
  useEffect(() => () => useToastHost.setState({ settingsToken: null }), []);
  return (
    <Host testID="expoSettingsSheet" style={styles.anchor} pointerEvents="none">
      <BottomSheet isPresented={open} presentationToken={generation} onIsPresentedChange={presentationIgnored} onPresentation={settingsSheetPresentation}>
        <SettingsNavigation />
      </BottomSheet>
    </Host>
  );
}

const presentationIgnored = () => undefined;

function settingsSheetPresentation({ phase, token }: { phase: "appear" | "disappear" | "release" | "dismiss"; token: number }) {
  if (phase === "release" || phase === "dismiss") closeSettingsFrom(token);
  if (phase === "appear" || phase === "dismiss") noteToastHostSettings(phase, token);
}

function useRefreshWhileOpen(open: boolean) {
  useEffect(() => {
    if (open) void refreshSettings();
  }, [open]);
}

export function SettingsNavigation() {
  const open = useSettingsNav((s) => s.open);
  const stack = useSettingsNav((s) => s.stack);
  const look = useProfileLook();
  const dark = useTheme().dark;
  const glass = useNativeChromeUsesGlass();
  const generation = useSettingsNav((s) => s.generation);
  useAppIconOffered();
  const kept = useRef({ stack, generation });
  if (open && stack.length) kept.current = { stack, generation };
  const shown = open ? stack : kept.current.stack;
  const shownGeneration = open ? generation : kept.current.generation;
  const path = settingsPath(shown);
  const onPath = new Set(path);
  const seen = useRef<{ open: boolean; keys: Set<string> }>({ open, keys: new Set() });
  if (open && !seen.current.open) seen.current = { open, keys: new Set() };
  else seen.current.open = open;
  for (const key of path) seen.current.keys.add(key);
  const destinations = [...new Set([...settingsDestinationKeys(shown), ...seen.current.keys])];
  return (
    <NavigationStack key={shownGeneration} path={path} onPathChange={(path) => followSettingsPath(path, shownGeneration)} modifiers={modifierList(profileLook({ ...nativeLookColors(look, dark), usesGlass: glass }))}>
      <StackRoot route={shown[0]} />
      {destinations.map((key) => (
        <NavigationDestination key={key} value={key}>
          <Destination routeKey={key} pushed={seen.current.keys.has(key)} opened={onPath.has(key)} showing={open && onPath.has(key)} />
        </NavigationDestination>
      ))}
    </NavigationStack>
  );
}

const BRINGS_OWN_DISMISS = new Set<SettingsRoute["page"]>(["syncConnect"]);

function StackRoot({ route }: { route: SettingsRoute | undefined }) {
  const Converted = route && route.page !== "root" ? CONVERTED[route.page] : undefined;
  if (!route || !Converted) return <ExpoSettingsRoot />;
  if (BRINGS_OWN_DISMISS.has(route.page)) return <Converted route={route} />;
  return (
    <ExpoSettingsDone>
      <Converted route={route} />
    </ExpoSettingsDone>
  );
}

export const HERO_TITLED = new Set<SettingsRoute["page"]>(["sync", "syncConnect", "filterLists"]);

export const placeholderTitle = (page: SettingsRoute["page"]) => (HERO_TITLED.has(page) ? "" : TITLES[page]);

const HELD_UNTIL_PUSHED = new Set<SettingsRoute["page"]>(["sync", "syncConnect", "syncWords", "clearData", "trustedSites", "myFilters", "talkToMeNotices"]);

export const drawnBeforePush = (page: SettingsRoute["page"]) => CONVERTED[page] !== undefined && !HELD_UNTIL_PUSHED.has(page);

function Destination({ routeKey, pushed, opened, showing }: { routeKey: string; pushed: boolean; opened: boolean; showing: boolean }) {
  const route = settingsRouteFromKey(routeKey);
  if (!route) return null;
  const Converted = CONVERTED[route.page];
  if (Converted && (pushed || drawnBeforePush(route.page))) {
    return (
      <SettingsPageOpenedContext.Provider value={opened}>
        <Converted route={route} />
      </SettingsPageOpenedContext.Provider>
    );
  }
  if (!pushed) return <VStack modifiers={modifierList(navigationTitle(placeholderTitle(route.page)), navigationBarTitleDisplayMode("inline"), settingsChrome(), accessibilityHidden(true))}>{null}</VStack>;
  return (
    <VStack modifiers={modifierList(navigationTitle(TITLES[route.page]), navigationBarTitleDisplayMode("inline"), ignoreSafeArea({ edges: "bottom" }), settingsChrome())}>
      <RNHostView>
        <View style={styles.fill}>
          <SettingsHostedContext.Provider value>
            <SettingsPageOpenedContext.Provider value={showing}>
              <SettingsPageFor route={route} />
            </SettingsPageOpenedContext.Provider>
          </SettingsHostedContext.Provider>
        </View>
      </RNHostView>
    </VStack>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  anchor: { position: "absolute", width: 0, height: 0 },
});
