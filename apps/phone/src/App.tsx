import { startTransition, useDeferredValue, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { liveTab } from "./state/tabs/tabIndex";
import { labTrace } from "./platform/lab";
import { MiniPlayer } from "./components/media/MiniPlayer";
import { FrameProbe, touchProbe } from "./components/perf/FrameProbe";
import { beginInteraction, countRender, INTERACTION_WINDOW_MS, interactionPerfEnabled } from "./state/app/interactionPerf";
import { AppState, BackHandler, Platform, StyleSheet, useWindowDimensions, View } from "react-native";
import { GestureHandlerRootView } from "react-native-gesture-handler";
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import { BrowsingScreen } from "./components/browsing/BrowsingScreen";
import { PageParked } from "./components/browsing/pageParked";
import { MaterialBarProvider, PersistentMaterialBar } from "./components/browsing/PersistentMaterialBar";
import { SearchTray } from "./components/search/SearchTray";
import { StartScreen } from "./components/search/StartScreen";
import { ArchiveView } from "./components/tabs/ArchiveView";
import { TabDeck } from "./components/tabs/TabDeck";
import { tabSwitchCuts } from "./state/browse/tabSwitch";
import { OnboardingView } from "./components/onboarding/OnboardingView";
import { ImportFailedView } from "./components/upgrade/ImportFailedView";
import { ExpoSettingsSheet } from "./components/settings/ExpoSettingsStack";
import { ExpoArchiveSheet } from "./components/tabs/ExpoArchive";
import { ExpoSpacesSheet } from "./components/sync/ExpoSpaces";
import { ExpoLibrarySheet } from "./components/library/ExpoLibrary";
import { MaterialLibrary } from "./components/library/MaterialLibrary";
import { LibraryView } from "./components/library/LibraryView";
import { closeLibrary, useLibrary } from "./state/library/store";
import { SettingsView } from "./components/settings/SettingsView";
import { settingsShowTwoPanes } from "./components/settings/settingsPaneLayout";
import { SpacesView } from "./components/sync/SpacesView";
import { ToastHost } from "./components/toasts/ToastHost";
import { DesignProvider, followDesign, tabsMotion, useDesign, usePageUnderBars, useTheme, DEFAULT_PROFILE_COLOR, FrostSource, FullSheet, OverlayHost, PROFILE_PRESETS, onDrawnMenuActionChosen, onDrawnMenuOpened, onNativeMenuOpened, ProfileLookContext, Shade, SheetBackground, SURFACES_FROST } from "./components/ui";
import { useLook } from "./state/sync/hooks";
import { startSettingsSources } from "./state/settings/actions";
import { startSync } from "./state/sync/actions";
import { setSpacesDesign } from "./state/sync/store";
import { setAppearanceDesign, useDarkScheme } from "./state/settings/appearance";
import { useAppIconFollowsTheme } from "./state/settings/appIcon";
import { useSettingsNav } from "./state/settings/hooks";
import { offerBrowseForMePage, offerPageSummaryPage, offerSyncPages, offerTalkToMeNotices } from "./state/settings/nav";
import { watchPasswords } from "./state/settings/passwords";
import { talkToMeOffered } from "./state/browseForMe/talkToMe";
import { PHONON_NOTICES } from "./state/settings/phononNotices";
import { useOnboarding } from "./state/onboarding/hooks";
import { bootApp, useBoot } from "./state/app/boot";
import { startLinks } from "./state/links/links";
import { startFullPageCapture } from "./platform/fullPageCapture";
import { useBaseSystemBars, useSystemBars } from "./state/app/systemBars";
import { useSearchFromDockedMenu, useSearchOpen, useSearchOrigin } from "./state/search/hooks";
import { useLeavingTab, useOpeningTab, usePrimedTab, useSheet, useSurface } from "./state/browse/hooks";
import { reportShownPage, startShownPage } from "./state/browse/shownPageSource";
import { appBecameActive, appWillResignActive, closeArchive, deckPullInFlight, goBackToStartIfEmpty, keepFrontPictureCurrent, startBrowser, tellStoreHealth, type Surface } from "./state/browse/store";
import { refreshHiddenDeck, resizeRoot } from "./state/browse/deckHold";
import { useDeckStandbyWanted } from "./state/browse/deckStandby";
import { deckPullGrowing } from "./state/browse/deckPull";
import { noteScreenLayout, noteWindowShape } from "./state/app/landscapeCount";
import { DUO_CANVAS, reportScreenLayout, useScreenLayout } from "./state/app/screenLayout";
import { DuoBrowsing } from "./components/duo/DuoBrowsing";
import { ScreenLayoutProbe } from "@ardia/phone-native";
import { handleSystemBack, startPageUi } from "./state/page/actions";
import { VoiceSearchView } from "./components/search/VoiceSearchView";
import { useVoicePresented } from "./state/voice/store";
import Animated, { useAnimatedStyle, useSharedValue } from "react-native-reanimated";
import { closeSettings } from "./state/settings/nav";
import { applyLaunchSettings, runLaunchScenario } from "./state/app/launch";
import { appStateChanged } from "./state/app/appStateChange";
import { rememberLaunchLookOnLeaving, useLaunchLook } from "./state/app/launchLook";
import { frontSheet } from "./state/settings/settingsRules";
import { inkLayer, lightStatusIcons, underStatusBar } from "./lib/statusInk";
import { usePageTopTone } from "./state/browse/hooks";
import { tabsInk } from "./components/ui/tokens";
import { whenIdle } from "./lib/whenIdle";
import { countUsage, reportLaunch, startTelemetry } from "./state/telemetry/telemetry";
import { useIncognito, useShownTabId } from "./state/tabs/hooks";
import { markInterfaceDrawn } from "./platform/launch";
import { syncOffered } from "./state/sync/offer";
import { browsingPrivately, countDrawnMenu, countDrawnMenuAction, countNativeMenu } from "./state/browse/menuCounts";
import { browseForMeOffered } from "./state/browseForMe/offer";
import { pageSummaryChoiceOffered } from "./state/pageSummary/store";
import { listenForBrowseForMe } from "./state/browseForMe/events";
import { followDynamicScheme } from "./state/app/dynamicScheme";
import { useMaterialTheme } from "./components/ui/materialTheme";
import type { Design } from "./lib/design";
import { onMaterialBackSwiped } from "./components/ui/MaterialSurfaces";
import { onGestureAccessibilityLongPress } from "./components/ui/gesturePressableActions";
import { useTabs } from "./state/tabs/store";
import { startUpdateChecks } from "./state/appUpdate/store";
import { afterLaunchClear, clearDataLeftFromLastSession, clearDataOnLeaving, exitClearBecameActive, listenForLeaving } from "./state/privacy/store";

export default function App() {
  useState(() =>
    bootApp(() => {
      offerSyncPages(syncOffered);
      offerBrowseForMePage(browseForMeOffered);
      offerTalkToMeNotices(() => talkToMeOffered() || PHONON_NOTICES !== null);
      offerPageSummaryPage(pageSummaryChoiceOffered);
      followDesign(applyDesign);
      startTelemetry();
      startBrowser(applyLaunchSettings, clearDataLeftFromLastSession);
      listenForLeaving();
      startShownPage();
      startPageUi();
      startFullPageCapture();
      startSettingsSources();
      if (syncOffered()) {
        startSync();
        watchPasswords();
      }
      return afterLaunchClear(() => {
        startLinks();
        listenForBrowseForMe();
        runLaunchScenario();
      });
    }),
  );
  const ready = useBoot((s) => s.ready);
  const importFailed = useBoot((s) => s.failures > 0);
  useEffect(() => {
    if (!ready) return;
    const frame = requestAnimationFrame(() => {
      tellStoreHealth();
      if (Platform.OS === "android") followDynamicScheme();
      void reportLaunch(Date.now());
      startUpdateChecks();
    });
    return () => cancelAnimationFrame(frame);
  }, [ready]);
  useEffect(() => {
    if (!ready) return;
    const frame = requestAnimationFrame(() => beginInteraction("launch", INTERACTION_WINDOW_MS.launch));
    return () => cancelAnimationFrame(frame);
  }, [ready]);
  const dark = useDarkScheme();
  const look = useLook(PROFILE_PRESETS, DEFAULT_PROFILE_COLOR);
  useLaunchLook(PROFILE_PRESETS, DEFAULT_PROFILE_COLOR);
  useAppIconFollowsTheme(look, dark, PROFILE_PRESETS);
  useBaseSystemBars(dark);
  useEffect(() => {
    const back = BackHandler.addEventListener("hardwareBackPress", () => useBoot.getState().ready && handleSystemBack());
    const state = AppState.addEventListener("change", (next) => {
      appStateChanged(
        next,
        {
          sessionReturned: exitClearBecameActive,
          becameActive: appBecameActive,
          resignActive: appWillResignActive,
          reportShownPage,
          rememberLaunchLook: rememberLaunchLookOnLeaving,
          wentToBackground: clearDataOnLeaving,
        },
        useBoot.getState().ready,
      );
    });
    return () => {
      back.remove();
      state.remove();
    };
  }, []);
  return (
    <GestureHandlerRootView style={styles.root} onLayout={(event) => resizeRoot(event.nativeEvent.layout.width, event.nativeEvent.layout.height)} {...(interactionPerfEnabled() ? touchProbe : null)}>
      <SafeAreaProvider>
        <ScreenLayoutProbe onLayoutChange={reportScreenLayout} />
        <ProfileLookContext.Provider value={look}>
          <OverlayHost>{ready ? <DuoCanvasFrame><Surfaces /></DuoCanvasFrame> : importFailed ? <ImportFailedView /> : null}</OverlayHost>
          {ready || importFailed ? <InterfaceDrawnSignal /> : null}
          {interactionPerfEnabled() ? <FrameProbe /> : null}
        </ProfileLookContext.Provider>
      </SafeAreaProvider>
    </GestureHandlerRootView>
  );
}

function InterfaceDrawnSignal() {
  useEffect(() => {
    const frame = requestAnimationFrame(markInterfaceDrawn);
    return () => cancelAnimationFrame(frame);
  }, []);
  return null;
}

const SYSTEM_SHEETS = Platform.OS === "ios";

function applyDesign(design: Design) {
  setSpacesDesign(design);
  setAppearanceDesign(design);
  if (design === "material") followDynamicScheme();
}

onNativeMenuOpened(countNativeMenu);
onDrawnMenuOpened(countDrawnMenu);
if (Platform.OS === "android") onDrawnMenuActionChosen(countDrawnMenuAction);

onGestureAccessibilityLongPress(() => {
  if (!browsingPrivately()) countUsage("accessibility_longpress_actions");
});

onMaterialBackSwiped(() => {
  if (!useTabs.getState().incognito) countUsage("material_back_swiped");
});

function useUnderStatusBar(surface: "start" | "deck" | "browsing", tabId: string | null, deck: string, incognito: boolean): string {
  const theme = useTheme();
  const stored = useTabs((s) => liveTab(s, tabId)?.themeColorHex ?? null);
  const pageTop = usePageTopTone(tabId, stored);
  const blankPage = usePageUnderBars() ? theme.pageSurface : theme.canvas;
  const start = incognito ? tabsInk.incognitoBackdrop[0] : (theme.start.colors[0] ?? theme.canvas);
  return underStatusBar({ surface, pageTop, blankPage, start, deck });
}

export function Surfaces() {
  const { width } = useWindowDimensions();
  const { left, right } = useSafeAreaInsets();
  const surface = useSurface();
  const sheet = useSheet();
  const tabId = useShownTabId();
  const opening = useOpeningTab();
  const primed = usePrimedTab();
  const leaving = useLeavingTab();
  const design = useDesign();
  const material = design === "material";
  const settings = useSettingsNav((s) => !s.open ? "closed" : s.stack.at(-1)?.page === "myFilters" ? "filters" : "open");
  const settingsOpen = settings !== "closed";
  const onboarding = useOnboarding((s) => s.showing);
  const searching = useSearchOpen();
  const searchFromMenu = useSearchFromDockedMenu();
  const voice = useVoicePresented();
  const voiceSeen = useLatch(voice);
  const onboardingSeen = useLatch(onboarding);
  const sheetProgress = useSharedValue(0);
  const settingsWarm = useWarmAfterLaunch();
  const libraryOpen = useLibrary((s) => s.open);
  const libraryCovers = material && libraryOpen;
  const systemSheet = SYSTEM_SHEETS && (settingsOpen || libraryOpen || sheet === "archive" || sheet === "spaces");
  const front = frontSheet(settingsOpen && !SYSTEM_SHEETS, SYSTEM_SHEETS && (sheet === "archive" || sheet === "spaces") ? null : sheet, libraryOpen && !SYSTEM_SHEETS && !libraryCovers);
  const wideSettings = front === "settings" && settingsShowTwoPanes(width - left - right);
  const sheetCovers = front !== null || systemSheet;
  const deferredDesign = useDeferredValue(design);
  const backgroundDesign = sheetCovers ? deferredDesign : design;
  const backgroundMaterial = backgroundDesign === "material";
  const pageOverDeck = backgroundDesign === "redesigned";
  const pageUnderDeck = surface === "deck" && tabId !== null && (tabId === opening || tabId === leaving);
  const theme = useTheme();
  countRender("Surfaces");
  const incognito = useIncognito();
  const layer = inkLayer({ onboarding, voice, sheet: sheetCovers, searching: searching || libraryCovers, surface });
  const incognitoScheme = useMaterialTheme(true).scheme;
  const behind = material && incognito ? incognitoScheme.surface : theme.backdrop[0];
  const settingsFullScreen = material && front === "settings";
  const under = useUnderStatusBar(surface, tabId, behind, incognito);
  const searchOrigin = useSearchOrigin();
  const searchDim = searching && searchOrigin === "page" && !material ? theme.trayDim : null;
  const lightIcons = settingsFullScreen && layer === "sheet" ? theme.dark : lightStatusIcons(layer, { cover: behind, under, deck: behind, searchDim, incognito: incognito && !libraryCovers });
  useEffect(goBackToStartIfEmpty, [tabId, surface]);
  const duo = useScreenLayout((s) => s.layout.name === "wide" || s.layout.name === "split");
  const deckMounted = useDeckStandby(surface, surface === "browsing" && tabId !== null && opening === null && leaving === null && !searching && !voice && !onboarding && front === null, tabId);
  const keepsBar = tabSwitchCuts() && pageOverDeck && surface === "deck";
  const [frontPage, setFrontPage] = useState<string | null>(null);
  const nowFront = duo ? null : surface === "browsing" ? tabId : surface === "deck" && frontPage === tabId ? frontPage : null;
  if (nowFront !== frontPage) setFrontPage(nowFront);
  const keptBefore = useRef<string | null>(null);
  useEffect(() => {
    if (keptBefore.current && frontPage === null) labTrace(`PAGELAB front page released ${keptBefore.current}${duo ? " for the wide or split layout" : ""}`);
    keptBefore.current = frontPage;
  }, [frontPage, duo]);
  const keepsPage = pageOverDeck && surface === "deck" && tabId !== null && tabId === frontPage;
  const keptOnly = keepsPage && !keepsBar && !pageUnderDeck;
  const primedPage = !duo && !keepsBar && surface === "deck" && opening === null && primed !== null && primed !== tabId ? primed : null;
  const pageTab = primedPage ?? tabId;
  const page = !duo && (surface === "browsing" || pageUnderDeck || keepsBar || keepsPage || primedPage !== null) && pageTab ? <BrowsingScreen tabId={pageTab} primed={primedPage !== null} /> : null;
  const deck = !duo && deckMounted ? <TabDeck key="deck" /> : null;
  const pageLayer = page && pageTab ? (
    <PageLayer key="page" away={surface === "deck" && !keepsBar && !(tabId === opening && deckPullGrowing() === tabId)} parked={keptOnly && primedPage === null} unseen={primedPage !== null || keptOnly || (!keepsBar && pageOverDeck && surface === "deck" && tabId === opening && deckPullGrowing() !== tabId)}>
      {page}
    </PageLayer>
  ) : null;
  return (
    <>
      <LandscapeCount />
      <DesignProvider design={backgroundDesign}>
        <SheetBackground progress={sheetProgress}>
          <MaterialBarProvider enabled={backgroundMaterial && !duo}>
            <Layer covered={onboarding || voice} muted={sheetCovers || libraryCovers}>
              <Shade shaded={searching && !(backgroundMaterial && searchFromMenu)}>
                <FrostSource name={SURFACES_FROST} style={StyleSheet.absoluteFill} pointerEvents="box-none" collapsable={false}>
                  {duo && surface !== "start" ? <DuoBrowsing /> : null}
                  {pageOverDeck ? [deck, pageLayer] : [pageLayer, deck]}
                  {surface === "start" ? <StartScreen /> : null}
                  {backgroundMaterial ? <PersistentMaterialBar /> : null}
                </FrostSource>
              </Shade>
              <MiniPlayer />
              <SearchTray />
            </Layer>
          </MaterialBarProvider>
        </SheetBackground>
      </DesignProvider>
      <Layer covered={onboarding || voice}>
        <FullSheet sheet={front} fullScreenSheet="settings" warm={settingsWarm && !SYSTEM_SHEETS && !material ? "settings" : null} dragEnabled={settings !== "filters" && !wideSettings} progress={sheetProgress} onDismiss={front === "settings" ? closeSettings : front === "library" ? closeLibrary : closeArchive}>
          {(shown) => (shown === "settings" ? <SettingsView /> : shown === "library" ? <LibraryView /> : shown === "archive" ? <ArchiveView /> : <SpacesView />)}
        </FullSheet>
      </Layer>
      {SYSTEM_SHEETS ? <ExpoSettingsSheet /> : null}
      {SYSTEM_SHEETS ? <ExpoArchiveSheet /> : null}
      {SYSTEM_SHEETS ? <ExpoSpacesSheet /> : null}
      {SYSTEM_SHEETS ? <ExpoLibrarySheet /> : null}
      {material ? <MaterialLibrary /> : null}
      <Layer covered={onboarding}>{voiceSeen ? <VoiceSearchView /> : null}</Layer>
      {onboardingSeen ? <OnboardingView /> : null}
      <ToastHost covered={sheetCovers || libraryCovers || onboarding || voice} />
      {lightIcons !== null ? <LayerInk key={layer} light={lightIcons} /> : null}
    </>
  );
}

const PAGE_UNSEEN_AWAY = 100_000;

function PageLayer({ away, parked, unseen, children }: { away: boolean; parked: boolean; unseen: boolean; children: ReactNode }) {
  return (
    <View
      testID="pageLayer"
      style={[StyleSheet.absoluteFill, unseen ? styles.unseen : null]}
      pointerEvents={away ? "none" : "box-none"}
      collapsable={false}
      importantForAccessibility={unseen || away ? "no-hide-descendants" : "auto"}
      accessibilityElementsHidden={unseen || away}
    >
      <PageParked.Provider value={parked}>{children}</PageParked.Provider>
    </View>
  );
}

function DuoCanvasFrame({ children }: { children: ReactNode }) {
  const canvas = useScreenLayout((s) => s.canvas);
  if (!canvas) return <>{children}</>;
  return (
    <View testID="duoCanvas" style={styles.canvasBack}>
      <View style={[styles.canvas, { width: canvas.width, height: canvas.height }]}>{children}</View>
    </View>
  );
}

function LandscapeCount() {
  const { width, height } = useWindowDimensions();
  const layout = useScreenLayout((s) => s.layout.name);
  const hinge = useScreenLayout((s) => s.hinge);
  useEffect(() => noteWindowShape(width, height), [width, height]);
  useEffect(() => noteScreenLayout(layout, hinge), [layout, hinge]);
  return null;
}

function useDeckStandby(surface: Surface, pageSettled: boolean, pageId: string | null) {
  const [standby, setStandby] = useState(false);
  if (surface === "deck" && !standby) setStandby(true);
  if (surface === "start" && standby) setStandby(false);
  const wanted = useDeckStandbyWanted();
  const [answered, setAnswered] = useState(wanted);
  if (answered !== wanted) {
    setAnswered(wanted);
    if (surface === "browsing" && !standby) setStandby(true);
  }
  useEffect(() => {
    if (!pageSettled) return;
    return whenIdle(() => {
      keepFrontPictureCurrent();
      if (!standby) startTransition(() => setStandby(true));
      else if (!deckPullInFlight()) refreshHiddenDeck();
    }, tabsMotion.deckStandby, tabsMotion.deckStandbyIdle);
  }, [pageSettled, pageId, standby]);
  return surface !== "start" && (standby || surface === "deck");
}

const SETTINGS_WARM_AFTER_MS = 1500;
const SETTINGS_WARM_IDLE_MS = 3000;

function useWarmAfterLaunch() {
  const [warm, setWarm] = useState(false);
  useEffect(() => whenIdle(() => startTransition(() => setWarm(true)), SETTINGS_WARM_AFTER_MS, SETTINGS_WARM_IDLE_MS), []);
  return warm;
}

function LayerInk({ light }: { light: boolean }) {
  useSystemBars(light);
  return null;
}

const COVER_SETTLE_MS = 450;

function useLatch(on: boolean) {
  const [seen, setSeen] = useState(on);
  if (on && !seen) setSeen(true);
  return seen || on;
}

function Layer({ covered, muted = false, children }: { covered: boolean; muted?: boolean; children: ReactNode }) {
  const [settled, setSettled] = useState(covered);
  useEffect(() => {
    if (!covered) return;
    const settle = setTimeout(() => setSettled(true), COVER_SETTLE_MS);
    return () => {
      clearTimeout(settle);
      setSettled(false);
    };
  }, [covered]);
  const parked = covered && settled;
  return (
    <View
      style={[StyleSheet.absoluteFill, parked ? styles.unseen : null]}
      pointerEvents={covered || muted ? "none" : "box-none"}
      collapsable={false}
      importantForAccessibility={covered || muted ? "no-hide-descendants" : "auto"}
      accessibilityElementsHidden={covered || muted}
    >
      {children}
    </View>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
  unseen: { transform: [{ translateX: PAGE_UNSEEN_AWAY }] },
  canvasBack: { position: "absolute", top: 0, left: 0, right: 0, bottom: 0, backgroundColor: "#000000", alignItems: "center", justifyContent: "center" },
  canvas: { borderRadius: DUO_CANVAS.radius, borderCurve: "continuous", overflow: "hidden" },
});
